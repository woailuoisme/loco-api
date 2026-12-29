use base64::prelude::*;
use chrono::{Duration, Utc};
use loco_rs::prelude::*;
use rand::RngExt;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, EntityTrait, IntoActiveModel, QueryFilter,
    QueryOrder,
};
use uuid::Uuid;

use crate::common::config::sha256_hex;

pub use super::_entities::session::{ActiveModel, Column, Entity, Model};
pub type Session = Entity;

/// 默认会话有效期（7 天）
pub const SESSION_TTL_DAYS: i64 = 7;

#[async_trait::async_trait]
impl ActiveModelBehavior for ActiveModel {
    async fn before_save<C>(self, _db: &C, insert: bool) -> std::result::Result<Self, DbErr>
    where
        C: ConnectionTrait,
    {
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
    /// 会话是否已过期（`expires_at <= now` 与查询 `ExpiresAt.gt(now)` 边界严格一致）
    #[must_use]
    pub fn is_expired(&self) -> bool {
        self.expires_at <= Utc::now()
    }

    /// 7 天滑动窗口续期（若距离到期时间不足 6 天则自动延长至 7 天）
    pub async fn touch_sliding_window(&self, db: &impl ConnectionTrait) -> ModelResult<Self> {
        let now = Utc::now();
        let target_expiry = now + Duration::days(SESSION_TTL_DAYS);
        let threshold = now + Duration::days(SESSION_TTL_DAYS - 1);

        if self.expires_at < threshold {
            let mut active = self.clone().into_active_model();
            active.expires_at = Set(target_expiry.into());
            Ok(active.update(db).await?)
        } else {
            Ok(self.clone())
        }
    }

    /// 设置会话当前激活的组织
    pub async fn set_active_organization(&self, db: &impl ConnectionTrait, org_id: Option<Uuid>) -> ModelResult<Self> {
        let mut active = self.clone().into_active_model();
        active.active_organization_id = Set(org_id);
        Ok(active.update(db).await?)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// ② ActiveModel 钩子与字段行为
// ─────────────────────────────────────────────────────────────────────────────
impl ActiveModel {
    /// 消费式设置当前激活的组织
    pub async fn set_active_org(mut self, db: &impl ConnectionTrait, org_id: Option<Uuid>) -> ModelResult<Model> {
        self.active_organization_id = Set(org_id);
        Ok(self.update(db).await?)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// ③ 集合级查询与创建 (Entity)
// ─────────────────────────────────────────────────────────────────────────────
impl Entity {
    /// 生成 32 字节高熵安全的 URL-Safe Token (256-bit 熵)
    #[must_use]
    pub fn generate_token() -> String {
        let mut bytes = [0u8; 32];
        rand::rng().fill(&mut bytes);
        BASE64_URL_SAFE_NO_PAD.encode(bytes)
    }

    /// 对原始 Session Token 执行 SHA-256 哈希（数据库仅存哈希，不存明文 Token）
    #[must_use]
    pub fn hash_token(raw_token: &str) -> String {
        sha256_hex(raw_token)
    }

    /// 创建持久化会话记录，返回 `(持久化模型, 明文 Raw Token)`
    pub async fn create_session(
        db: &impl ConnectionTrait,
        user_id: Uuid,
        ip_address: Option<String>,
        user_agent: Option<String>,
    ) -> ModelResult<(Model, String)> {
        Self::create_with_impersonator(db, user_id, None, ip_address, user_agent).await
    }

    /// 管理员模拟指定用户签发专用会话，返回 `(持久化模型, 明文 Raw Token)`
    pub async fn create_impersonated_session(
        db: &impl ConnectionTrait,
        target_user_id: Uuid,
        admin_user_id: Uuid,
        ip_address: Option<String>,
        user_agent: Option<String>,
    ) -> ModelResult<(Model, String)> {
        Self::create_with_impersonator(db, target_user_id, Some(admin_user_id), ip_address, user_agent).await
    }

    async fn create_with_impersonator(
        db: &impl ConnectionTrait,
        user_id: Uuid,
        impersonated_by: Option<Uuid>,
        ip_address: Option<String>,
        user_agent: Option<String>,
    ) -> ModelResult<(Model, String)> {
        let now = Utc::now();
        let expires_at = (now + Duration::days(SESSION_TTL_DAYS)).into();
        let raw_token = Self::generate_token();
        let token_hash = Self::hash_token(&raw_token);

        let active = ActiveModel {
            user_id: Set(user_id),
            token: Set(token_hash),
            expires_at: Set(expires_at),
            ip_address: Set(ip_address),
            user_agent: Set(user_agent),
            active_organization_id: Set(None),
            impersonated_by: Set(impersonated_by),
            ..Default::default()
        };
        let session = active.insert(db).await?;
        Ok((session, raw_token))
    }

    /// 根据明文 Session Token 查找有效活跃会话（先哈希再查唯一索引）
    pub async fn find_valid_by_token(db: &impl ConnectionTrait, raw_token: &str) -> ModelResult<Option<Model>> {
        let token_hash = Self::hash_token(raw_token);
        Ok(Self::find()
            .filter(Column::Token.eq(token_hash))
            .filter(Column::ExpiresAt.gt(Utc::now()))
            .one(db)
            .await?)
    }

    /// 获取用户所有未过期的活跃会话列表（追加 `id DESC` 保证确定性排序）
    pub async fn find_active_by_user(db: &impl ConnectionTrait, user_id: Uuid) -> ModelResult<Vec<Model>> {
        Ok(Self::find()
            .filter(Column::UserId.eq(user_id))
            .filter(Column::ExpiresAt.gt(Utc::now()))
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .all(db)
            .await?)
    }

    /// 吊销指定明文 Token 的会话
    pub async fn revoke_by_token(db: &impl ConnectionTrait, raw_token: &str) -> ModelResult<bool> {
        let token_hash = Self::hash_token(raw_token);
        let res = Self::delete_many()
            .filter(Column::Token.eq(token_hash))
            .exec(db)
            .await?;
        Ok(res.rows_affected > 0)
    }

    /// 原子吊销指定用户的指定明文 Token 会话（单条带 `user_id` 条件的 `DELETE`）
    pub async fn revoke_by_token_for_user(
        db: &impl ConnectionTrait,
        raw_token: &str,
        user_id: Uuid,
    ) -> ModelResult<bool> {
        let token_hash = Self::hash_token(raw_token);
        let res = Self::delete_many()
            .filter(Column::Token.eq(token_hash))
            .filter(Column::UserId.eq(user_id))
            .exec(db)
            .await?;
        Ok(res.rows_affected > 0)
    }

    /// 吊销用户指定 ID 的会话（限本人会话）
    pub async fn revoke_by_id_for_user(
        db: &impl ConnectionTrait,
        session_id: Uuid,
        user_id: Uuid,
    ) -> ModelResult<bool> {
        let res = Self::delete_many()
            .filter(Column::Id.eq(session_id))
            .filter(Column::UserId.eq(user_id))
            .exec(db)
            .await?;
        Ok(res.rows_affected > 0)
    }

    /// 吊销当前用户除当前明文 Token 之外的所有会话
    pub async fn revoke_other_sessions(
        db: &impl ConnectionTrait,
        user_id: Uuid,
        current_raw_token: &str,
    ) -> ModelResult<u64> {
        let token_hash = Self::hash_token(current_raw_token);
        let res = Self::delete_many()
            .filter(Column::UserId.eq(user_id))
            .filter(Column::Token.ne(token_hash))
            .exec(db)
            .await?;
        Ok(res.rows_affected)
    }

    /// 吊销当前用户的所有会话
    pub async fn revoke_all_sessions(db: &impl ConnectionTrait, user_id: Uuid) -> ModelResult<u64> {
        let res = Self::delete_many().filter(Column::UserId.eq(user_id)).exec(db).await?;
        Ok(res.rows_affected)
    }

    /// 清理所有已过期的会话记录
    pub async fn delete_expired(db: &impl ConnectionTrait) -> ModelResult<u64> {
        let res = Self::delete_many()
            .filter(Column::ExpiresAt.lte(Utc::now()))
            .exec(db)
            .await?;
        Ok(res.rows_affected)
    }

    /// 签发高熵 2FA Challenge 令牌（256-bit CSPRNG，DB 仅存 SHA-256 哈希）
    pub async fn create_two_factor_challenge(db: &impl ConnectionTrait, user_id: Uuid) -> ModelResult<String> {
        let raw_challenge = Self::generate_token();
        let identifier = format!(
            "two-factor-challenge:{}",
            super::verification::Entity::hash_value(&raw_challenge)
        );
        super::verification::Entity::create_record(db, &identifier, &user_id.to_string(), 300).await?;
        Ok(raw_challenge)
    }

    /// **全入口统一登录收尾闸门**：校验未删/未封禁 → 若开启 2FA 强制签发 Challenge → 否则签发 Session。
    ///
    /// 由密码登录、邮箱 OTP 登录、OAuth2 回调、One-Tap 回调共用，彻底杜绝 2FA 绕过。
    pub async fn issue_sign_in_outcome(
        db: &impl ConnectionTrait,
        user: super::user::Model,
        method: &str,
        ip_address: Option<String>,
        user_agent: Option<String>,
    ) -> crate::errors::AppResult<(crate::dtos::auth::SignInResponse, Option<String>)> {
        use crate::{
            dtos::auth::{AuthResource, SessionResource, SignInResponse, TwoFactorRedirectResource, UserResource},
            errors::AppError,
        };

        if user.is_deleted() {
            return Err(AppError::forbidden("Account has been deleted"));
        }
        if user.is_banned() {
            return Err(AppError::account_banned("Account is banned"));
        }

        if user.two_factor_enabled {
            let challenge_token = Self::create_two_factor_challenge(db, user.id).await?;
            return Ok((
                SignInResponse::from(TwoFactorRedirectResource::default()),
                Some(challenge_token),
            ));
        }

        let (session, raw_token) = Self::create_session(db, user.id, ip_address, user_agent).await?;
        let user = user.update_last_login(db, method).await?;
        let auth = AuthResource {
            token: raw_token,
            user: UserResource::from(user),
            session: Some(SessionResource::from(session)),
        };
        Ok((SignInResponse::from(auth), None))
    }

    /// 邮箱 + 密码登录（防时序枚举 + 统一 2FA 闸门）
    pub async fn sign_in_with_password(
        db: &DatabaseConnection,
        email: &str,
        raw_password: &str,
        require_admin: bool,
        ip_address: Option<String>,
        user_agent: Option<String>,
    ) -> crate::errors::AppResult<(crate::dtos::auth::SignInResponse, Option<String>)> {
        use crate::errors::AppError;

        let Some(user) = super::user::Entity::find_by_email(db, email).await? else {
            super::account::Entity::dummy_verify_password(raw_password).await;
            return Err(AppError::invalid_credentials("Invalid email or password"));
        };
        let Some(account) = super::account::Entity::find_credential_by_user(db, user.id).await? else {
            super::account::Entity::dummy_verify_password(raw_password).await;
            return Err(AppError::invalid_credentials("Invalid email or password"));
        };
        if !account.verify_password(raw_password).await {
            return Err(AppError::invalid_credentials("Invalid email or password"));
        }
        if require_admin && !user.is_admin() {
            return Err(AppError::forbidden("Access denied: admin role required"));
        }

        Self::issue_sign_in_outcome(db, user, "email", ip_address, user_agent).await
    }

    /// 退出模拟身份：原子事务内吊销模拟会话并重新签发管理员原身份会话
    pub async fn stop_impersonating(
        db: &DatabaseConnection,
        current_session: &Model,
        ip_address: Option<String>,
        user_agent: Option<String>,
    ) -> crate::errors::AppResult<crate::dtos::auth::AuthResource> {
        use crate::{
            dtos::auth::{AuthResource, SessionResource, UserResource},
            errors::AppError,
        };

        let admin_id = current_session
            .impersonated_by
            .ok_or_else(|| AppError::bad_request("Current session is not an impersonated session"))?;
        let current_session_id = current_session.id;

        db.transaction_async(async move |txn| {
            let admin_user = super::user::Entity::find_by_id(txn, admin_id)
                .await?
                .ok_or_else(|| AppError::not_found("Original admin user not found"))?;
            if !admin_user.is_admin() || admin_user.is_banned() {
                return Err(AppError::forbidden("Original admin account is no longer active"));
            }
            Self::delete_many()
                .filter(Column::Id.eq(current_session_id))
                .exec(txn)
                .await?;
            let (new_session, raw_token) = Self::create_session(txn, admin_user.id, ip_address, user_agent).await?;
            Ok(AuthResource {
                token: raw_token,
                user: UserResource::from(admin_user),
                session: Some(SessionResource::from(new_session)),
            })
        })
        .await
        .map_err(AppError::from)
    }
}
