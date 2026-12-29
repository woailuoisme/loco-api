use std::{fmt, str::FromStr};

use chrono::Utc;
use loco_rs::prelude::*;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, IntoActiveModel,
    QueryFilter,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    common::{
        config::is_http_url,
        consts::auth::{ROLE_ADMIN, ROLE_USER},
    },
    errors::{AppError, AppResult},
};

pub use super::_entities::user::{ActiveModel, Column, Entity, Model};
pub type User = Entity;

/// 全局系统角色白名单枚举（杜绝任意角色字符串落库）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum UserRole {
    #[default]
    User,
    Admin,
}

impl UserRole {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::User => ROLE_USER,
            Self::Admin => ROLE_ADMIN,
        }
    }
}

impl fmt::Display for UserRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for UserRole {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            ROLE_USER => Ok(Self::User),
            ROLE_ADMIN => Ok(Self::Admin),
            other => Err(format!("Unsupported role '{other}', allowed values: user, admin")),
        }
    }
}

/// 转义 PostgreSQL `LIKE` / `ILIKE` 模式通配符（`\`, `%`, `_`），配合 `ESCAPE '\'` 使用
#[must_use]
fn escape_like_pattern(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// 管理端用户列表查询参数 (由 DTO 归一化而来)
#[derive(Debug, Clone, Default)]
pub struct AdminUserQueryParams<'a> {
    /// 每页数量 (已 clamp)
    pub page_size: u64,
    /// SQL offset 偏移量
    pub offset: u64,
    /// 模糊搜索关键词 (匹配 email / name，大小写不敏感且转义通配符)
    pub search: Option<&'a str>,
    /// 角色精确过滤
    pub role: Option<&'a str>,
    /// 封禁状态过滤（与 `Model::is_banned()` 到期语义一致）
    pub banned: Option<bool>,
    /// 排序字段 (`createdAt` | `updatedAt` | `email` | `name` | `lastLoginAt`)
    pub sort_by: Option<&'a str>,
    /// 是否包含已软删用户
    pub include_deleted: bool,
}

#[derive(Debug, validator::Validate)]
struct UserFieldsValidator<'a> {
    #[validate(length(min = 1, max = 100))]
    name: &'a str,
    #[validate(email, length(min = 3, max = 255))]
    email: &'a str,
}

impl ActiveModel {
    /// 校验核心领域不变量（姓名长度、邮箱格式、角色白名单、头像 URL scheme）
    pub fn validate_invariants(&self) -> std::result::Result<(), DbErr> {
        let name = self.name.try_as_ref().map(String::as_str);
        let email = self.email.try_as_ref().map(String::as_str);
        if let (Some(name), Some(email)) = (name, email) {
            validator::Validate::validate(&UserFieldsValidator { name, email })
                .map_err(|e| DbErr::Custom(format!("Invalid user fields: {e}")))?;
        }
        if let Some(role) = self.role.try_as_ref()
            && UserRole::from_str(role).is_err()
        {
            return Err(DbErr::Custom(format!("Invalid user role: {role}")));
        }
        if let Some(Some(img)) = self.image.try_as_ref()
            && !is_http_url(img)
        {
            return Err(DbErr::Custom("Invalid image URL scheme".to_string()));
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl ActiveModelBehavior for ActiveModel {
    async fn before_save<C>(self, _db: &C, insert: bool) -> std::result::Result<Self, DbErr>
    where
        C: ConnectionTrait,
    {
        self.validate_invariants()?;
        let mut this = self;
        let now = Utc::now().into();
        if insert {
            if this.id.is_not_set() {
                this.id = Set(Uuid::now_v7());
            }
            if this.created_at.is_not_set() {
                this.created_at = Set(now);
            }
            this.updated_at = Set(now);
        } else if this.updated_at.is_unchanged() {
            this.updated_at = Set(now);
        }
        Ok(this)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// ① 单实例读写方法 (Model)
// ─────────────────────────────────────────────────────────────────────────────
impl Model {
    /// 检查用户是否具备管理员角色
    #[must_use]
    pub fn is_admin(&self) -> bool {
        self.role == ROLE_ADMIN
    }

    /// 管理员闸门：非管理员直接返回 403
    pub fn require_admin(&self) -> AppResult<()> {
        if self.is_admin() {
            Ok(())
        } else {
            Err(AppError::forbidden("Admin access required"))
        }
    }

    /// 检查用户是否已被封禁
    #[must_use]
    pub fn is_banned(&self) -> bool {
        if !self.banned {
            return false;
        }
        self.ban_expires.is_none_or(|exp| exp > Utc::now())
    }

    /// 检查用户是否已被软删除 (注销)
    #[must_use]
    pub fn is_deleted(&self) -> bool {
        self.deleted_at.is_some()
    }

    /// 检查用户状态是否正常活跃 (未被封禁、未被软删除)
    #[must_use]
    pub fn is_active(&self) -> bool {
        !self.is_banned() && !self.is_deleted()
    }

    /// 更新用户最后登录方式与登录时间
    pub async fn update_last_login(&self, db: &impl ConnectionTrait, method: &str) -> ModelResult<Self> {
        let mut active = self.clone().into_active_model();
        active.last_login_method = Set(Some(method.to_string()));
        active.last_login_at = Set(Some(Utc::now().into()));
        Ok(active.update(db).await?)
    }

    /// 封禁或解封用户
    pub async fn set_banned(
        &self,
        db: &impl ConnectionTrait,
        banned: bool,
        reason: Option<&str>,
        expires: Option<chrono::DateTime<chrono::FixedOffset>>,
    ) -> ModelResult<Self> {
        let mut active = self.clone().into_active_model();
        active.banned = Set(banned);
        active.ban_reason = Set(reason.map(ToString::to_string));
        active.ban_expires = Set(expires);
        Ok(active.update(db).await?)
    }

    /// 设置用户的两步验证开启状态
    pub async fn set_two_factor_enabled(&self, db: &impl ConnectionTrait, enabled: bool) -> ModelResult<Self> {
        let mut active = self.clone().into_active_model();
        active.two_factor_enabled = Set(enabled);
        Ok(active.update(db).await?)
    }

    /// 设置用户邮箱验证状态
    pub async fn set_email_verified(&self, db: &impl ConnectionTrait, verified: bool) -> ModelResult<Self> {
        let mut active = self.clone().into_active_model();
        active.email_verified = Set(verified);
        Ok(active.update(db).await?)
    }

    /// 设置并更新用户全局角色（经 `UserRole` 白名单校验）
    pub async fn set_role(&self, db: &impl ConnectionTrait, role: UserRole) -> ModelResult<Self> {
        let mut active = self.clone().into_active_model();
        active.role = Set(role.as_str().to_string());
        Ok(active.update(db).await?)
    }

    /// 软删除 (注销) 用户：仅写入 `deleted_at`，保留全部数据供审计
    pub async fn soft_delete(&self, db: &impl ConnectionTrait) -> ModelResult<Self> {
        let mut active = self.clone().into_active_model();
        active.deleted_at = Set(Some(Utc::now().into()));
        Ok(active.update(db).await?)
    }

    /// 按管理端请求更新用户可编辑资料字段（`image` 支持三态语义）
    pub async fn update_profile(
        &self,
        db: &impl ConnectionTrait,
        name: Option<String>,
        role: Option<UserRole>,
        image: Option<Option<String>>,
        email_verified: Option<bool>,
    ) -> ModelResult<Self> {
        let mut active = self.clone().into_active_model();
        if let Some(v) = name {
            active.name = Set(v.trim().to_string());
        }
        if let Some(v) = role {
            active.role = Set(v.as_str().to_string());
        }
        if let Some(v) = image {
            active.image = Set(v);
        }
        if let Some(v) = email_verified {
            active.email_verified = Set(v);
        }
        Ok(active.update(db).await?)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// ② 集合级查询、创建与跨表原子领域操作 (Entity)
// ─────────────────────────────────────────────────────────────────────────────
impl Entity {
    /// 根据主键 ID 查找用户 (排除已软删用户)
    pub async fn find_by_id(db: &impl ConnectionTrait, id: Uuid) -> ModelResult<Option<Model>> {
        Ok(Self::find()
            .filter(Column::Id.eq(id))
            .filter(Column::DeletedAt.is_null())
            .one(db)
            .await?)
    }

    /// 根据主键 ID 查找用户 (**包含**已软删用户，仅供管理端审计使用)
    pub async fn find_by_id_with_deleted(db: &impl ConnectionTrait, id: Uuid) -> ModelResult<Option<Model>> {
        Ok(Self::find().filter(Column::Id.eq(id)).one(db).await?)
    }

    /// 根据邮箱查找用户（命中 PostgreSQL `LOWER(email)` partial 唯一索引 `idx_user_email`）
    pub async fn find_by_email(db: &impl ConnectionTrait, email: &str) -> ModelResult<Option<Model>> {
        use sea_orm::sea_query::{Expr, ExprTrait, Func};

        let normalized = email.trim().to_lowercase();
        Ok(Self::find()
            .filter(Func::lower(Expr::col(Column::Email)).eq(normalized))
            .filter(Column::DeletedAt.is_null())
            .one(db)
            .await?)
    }

    /// 批量按邮箱查找已存在用户的归一化邮箱集合（用于 Excel 批量导入预检，避免 N+1 查询）
    pub async fn find_existing_emails(
        db: &impl ConnectionTrait,
        emails: &[String],
    ) -> ModelResult<std::collections::HashSet<String>> {
        use sea_orm::{
            QuerySelect,
            sea_query::{Expr, ExprTrait, Func},
        };

        if emails.is_empty() {
            return Ok(std::collections::HashSet::new());
        }
        let normalized: Vec<String> = emails.iter().map(|e| e.trim().to_lowercase()).collect();
        let rows: Vec<String> = Self::find()
            .select_only()
            .column(Column::Email)
            .filter(Func::lower(Expr::col(Column::Email)).is_in(normalized))
            .filter(Column::DeletedAt.is_null())
            .into_tuple()
            .all(db)
            .await?;

        Ok(rows.into_iter().map(|e| e.to_lowercase()).collect())
    }

    /// 统计有效管理员数量（须在事务内 `FOR UPDATE` 锁定，防止最后一名管理员被降级或删除）
    pub async fn lock_admin_ids(db: &impl ConnectionTrait) -> ModelResult<Vec<Uuid>> {
        use sea_orm::QuerySelect;

        Ok(Self::find()
            .select_only()
            .column(Column::Id)
            .filter(Column::Role.eq(ROLE_ADMIN))
            .filter(Column::DeletedAt.is_null())
            .lock_exclusive()
            .into_tuple()
            .all(db)
            .await?)
    }

    /// 创建用户（归一化邮箱、不伪造 `last_login_at`；仅登录动作才刷新最近登录时间）
    pub async fn create_user(
        db: &impl ConnectionTrait,
        email: &str,
        name: &str,
        role: Option<UserRole>,
        image: Option<String>,
    ) -> ModelResult<Model> {
        let active = ActiveModel {
            name: Set(name.trim().to_string()),
            email: Set(email.trim().to_lowercase()),
            email_verified: Set(false),
            image: Set(image),
            role: Set(role.unwrap_or(UserRole::User).as_str().to_string()),
            banned: Set(false),
            two_factor_enabled: Set(false),
            last_login_method: Set(None),
            ban_reason: Set(None),
            ban_expires: Set(None),
            last_login_at: Set(None),
            deleted_at: Set(None),
            ..Default::default()
        };
        Ok(active.insert(db).await?)
    }

    /// 邮箱 + 密码注册（原子事务内检查邮箱唯一、创建用户与密码凭据、签发会话）
    pub async fn register_with_password(
        db: &DatabaseConnection,
        email: &str,
        name: &str,
        raw_password: &str,
        image: Option<String>,
        ip_address: Option<String>,
        user_agent: Option<String>,
    ) -> AppResult<(Model, super::session::Model, String)> {
        let email = email.trim().to_lowercase();
        let name = name.trim().to_string();
        let password = raw_password.to_string();

        db.transaction_async(async move |txn| {
            if Self::find_by_email(txn, &email).await?.is_some() {
                return Err(AppError::email_exists("An account with this email already exists"));
            }
            let user = Self::create_user(txn, &email, &name, None, image).await.map_err(|e| {
                if AppError::is_model_unique_violation(&e) {
                    AppError::email_exists("An account with this email already exists")
                } else {
                    AppError::from(e)
                }
            })?;
            super::account::Entity::create_credential(txn, user.id, &email, &password).await?;
            let (session, raw_token) =
                super::session::Entity::create_session(txn, user.id, ip_address, user_agent).await?;
            let user = user.update_last_login(txn, "email").await?;
            Ok((user, session, raw_token))
        })
        .await
        .map_err(AppError::from)
    }

    /// 管理端创建用户（原子事务内防重与并发唯一键映射 409）
    pub async fn admin_create_user(
        db: &DatabaseConnection,
        email: &str,
        name: &str,
        role: Option<UserRole>,
        image: Option<String>,
        email_verified: bool,
    ) -> AppResult<Model> {
        let email = email.trim().to_lowercase();
        let name = name.trim().to_string();

        db.transaction_async(async move |txn| {
            if Self::find_by_email(txn, &email).await?.is_some() {
                return Err(AppError::email_exists("Email address is already registered"));
            }
            let user = Self::create_user(txn, &email, &name, role, image).await.map_err(|e| {
                if AppError::is_model_unique_violation(&e) {
                    AppError::email_exists("Email address is already registered")
                } else {
                    AppError::from(e)
                }
            })?;
            if email_verified {
                Ok(user.set_email_verified(txn, true).await?)
            } else {
                Ok(user)
            }
        })
        .await
        .map_err(AppError::from)
    }

    /// 管理端统一软删用户（单一原子事务：撤会话 + 删密码/OAuth 凭据 + 软删 + 禁止删掉最后一名管理员或自己）
    pub async fn admin_soft_delete_with_cleanup(
        db: &DatabaseConnection,
        actor_id: Uuid,
        target_user_id: Uuid,
    ) -> AppResult<Model> {
        if actor_id == target_user_id {
            return Err(AppError::bad_request("Cannot delete your own account"));
        }

        db.transaction_async(async move |txn| {
            let target = Self::find_by_id(txn, target_user_id)
                .await?
                .ok_or_else(|| AppError::not_found("User not found"))?;
            if target.is_admin() && Self::lock_admin_ids(txn).await?.len() <= 1 {
                return Err(AppError::bad_request("Cannot delete the last admin account"));
            }
            super::session::Entity::revoke_all_sessions(txn, target.id).await?;
            super::account::Entity::delete_by_user(txn, target.id).await?;
            Ok(target.soft_delete(txn).await?)
        })
        .await
        .map_err(AppError::from)
    }

    /// 管理端修改用户角色（防自降级与清零最后一名管理员）
    pub async fn admin_set_role(
        db: &DatabaseConnection,
        actor_id: Uuid,
        target_user_id: Uuid,
        new_role: UserRole,
    ) -> AppResult<Model> {
        db.transaction_async(async move |txn| {
            let target = Self::find_by_id(txn, target_user_id)
                .await?
                .ok_or_else(|| AppError::not_found("User not found"))?;

            if actor_id == target_user_id && new_role != UserRole::Admin {
                return Err(AppError::bad_request("Cannot demote your own admin role"));
            }
            if target.is_admin() && new_role != UserRole::Admin && Self::lock_admin_ids(txn).await?.len() <= 1 {
                return Err(AppError::bad_request("Cannot demote the last admin account"));
            }

            let updated = target.set_role(txn, new_role).await?;
            if target.is_admin() && new_role != UserRole::Admin {
                super::session::Entity::revoke_all_sessions(txn, target.id).await?;
            }
            Ok(updated)
        })
        .await
        .map_err(AppError::from)
    }

    /// 管理端封禁用户（事务内封禁 + 撤全部会话；安全校验 `ban_expires_in > 0` 且不溢出）
    pub async fn admin_ban_user(
        db: &DatabaseConnection,
        actor_id: Uuid,
        target_user_id: Uuid,
        reason: Option<&str>,
        ban_expires_in_secs: Option<i64>,
    ) -> AppResult<Model> {
        if actor_id == target_user_id {
            return Err(AppError::bad_request("Cannot ban your own account"));
        }

        const MAX_BAN_SECS: i64 = 100 * 365 * 86_400; // 100 年上限
        let expires = match ban_expires_in_secs {
            Some(secs) if secs <= 0 || secs > MAX_BAN_SECS => {
                return Err(AppError::bad_request(
                    "banExpiresIn must be between 1 and 3153600000 seconds",
                ));
            }
            Some(secs) => {
                let dur = chrono::Duration::try_seconds(secs)
                    .ok_or_else(|| AppError::bad_request("Invalid banExpiresIn duration"))?;
                let ts = Utc::now()
                    .checked_add_signed(dur)
                    .ok_or_else(|| AppError::bad_request("banExpiresIn overflows timestamp"))?;
                Some(ts.into())
            }
            None => None,
        };
        let reason_owned = reason.map(ToString::to_string);

        db.transaction_async(async move |txn| {
            let target = Self::find_by_id(txn, target_user_id)
                .await?
                .ok_or_else(|| AppError::not_found("User not found"))?;
            let updated = target.set_banned(txn, true, reason_owned.as_deref(), expires).await?;
            super::session::Entity::revoke_all_sessions(txn, target.id).await?;
            Ok(updated)
        })
        .await
        .map_err(AppError::from)
    }

    /// 构造转义通配符后的大小写无关 `LIKE` 模糊过滤条件
    fn search_condition(raw: &str) -> sea_orm::Condition {
        use sea_orm::{
            Condition,
            sea_query::{Expr, ExprTrait, Func, LikeExpr},
        };

        let pattern = format!("%{}%", escape_like_pattern(&raw.trim().to_lowercase()));
        let like_expr = LikeExpr::new(pattern).escape('\\');
        Condition::any()
            .add(Func::lower(Expr::col(Column::Email)).like(like_expr.clone()))
            .add(Func::lower(Expr::col(Column::Name)).like(like_expr))
    }

    /// 分页查询所有用户 (排除已软删用户，确定性排序 + 转义模糊搜索)
    pub async fn find_all_paginated(
        db: &impl ConnectionTrait,
        limit: u64,
        offset: u64,
        search_value: Option<&str>,
    ) -> ModelResult<(Vec<Model>, u64)> {
        use sea_orm::{PaginatorTrait, QueryOrder, QuerySelect};

        let mut query = Self::find().filter(Column::DeletedAt.is_null());
        if let Some(val) = search_value.map(str::trim).filter(|s| !s.is_empty()) {
            query = query.filter(Self::search_condition(val));
        }
        let total = query.clone().count(db).await?;
        let users = query
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .limit(limit)
            .offset(offset)
            .all(db)
            .await?;
        Ok((users, total))
    }

    /// 构建管理端用户过滤与确定性排序查询
    fn build_admin_query(params: &AdminUserQueryParams<'_>) -> sea_orm::Select<Entity> {
        use sea_orm::{Condition, QueryOrder, sea_query::NullOrdering};

        let mut query = Self::find();
        let now: chrono::DateTime<chrono::FixedOffset> = Utc::now().into();

        if !params.include_deleted {
            query = query.filter(Column::DeletedAt.is_null());
        }
        if let Some(role) = params.role {
            query = query.filter(Column::Role.eq(role));
        }
        if let Some(banned) = params.banned {
            let cond = if banned {
                Condition::all().add(Column::Banned.eq(true)).add(
                    Condition::any()
                        .add(Column::BanExpires.is_null())
                        .add(Column::BanExpires.gt(now)),
                )
            } else {
                Condition::any().add(Column::Banned.eq(false)).add(
                    Condition::all()
                        .add(Column::BanExpires.is_not_null())
                        .add(Column::BanExpires.lte(now)),
                )
            };
            query = query.filter(cond);
        }
        if let Some(val) = params.search.map(str::trim).filter(|s| !s.is_empty()) {
            query = query.filter(Self::search_condition(val));
        }

        let query = match params.sort_by.unwrap_or("createdAt") {
            "updatedAt" => query.order_by_desc(Column::UpdatedAt),
            "email" => query.order_by_asc(Column::Email),
            "name" => query.order_by_asc(Column::Name),
            "lastLoginAt" => query.order_by_with_nulls(Column::LastLoginAt, sea_orm::Order::Desc, NullOrdering::Last),
            _ => query.order_by_desc(Column::CreatedAt),
        };

        query.order_by_desc(Column::Id)
    }

    /// 管理端用户列表分页查询，支持过滤 (角色 / 封禁) 与排序。
    pub async fn find_all_admin_paginated(
        db: &impl ConnectionTrait,
        params: &AdminUserQueryParams<'_>,
    ) -> ModelResult<(Vec<Model>, u64)> {
        use sea_orm::{PaginatorTrait, QuerySelect};

        let query = Self::build_admin_query(params);
        let total = query.clone().count(db).await?;
        let users = query.limit(params.page_size).offset(params.offset).all(db).await?;
        Ok((users, total))
    }

    /// 管理端流式导出单批查询（跳过 `COUNT(*)` 全表计数）
    pub async fn find_admin_page(
        db: &impl ConnectionTrait,
        params: &AdminUserQueryParams<'_>,
    ) -> ModelResult<Vec<Model>> {
        use sea_orm::QuerySelect;

        Ok(Self::build_admin_query(params)
            .limit(params.page_size)
            .offset(params.offset)
            .all(db)
            .await?)
    }
}

impl crate::common::notifications::Notifiable for Model {
    fn route_notification_for_mail(&self) -> Option<String> {
        Some(self.email.clone())
    }

    fn route_notification_for_realtime(&self) -> Option<String> {
        Some(crate::common::realtime::RealtimeMessage::personal_channel(
            self.id.to_string(),
        ))
    }
}
