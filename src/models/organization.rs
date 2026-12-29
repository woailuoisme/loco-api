use chrono::Utc;
use loco_rs::model::ModelResult;
use sea_orm::{ActiveValue::Set, ColumnTrait, QueryFilter, QueryOrder, entity::prelude::*, sea_query::Func};
use uuid::Uuid;

pub use super::_entities::organization::{ActiveModel, Column, Entity, Model};
pub type Organization = Entity;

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

/// 归一化组织 Slug（去除首尾空白并转小写，与 PG `LOWER(slug)` 唯一索引严格一致）
#[must_use]
pub fn normalize_slug(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

// ─────────────────────────────────────────────────────────────────────────────
// ① 单实例领域逻辑 (Model)
// ─────────────────────────────────────────────────────────────────────────────
impl Model {
    /// 更新组织基本信息（`logo` / `metadata` 支持三态语义：`None`=保持不变，`Some(None)`=置空，`Some(Some(v))`=覆盖）
    pub async fn update_info(
        &self,
        db: &impl ConnectionTrait,
        name: Option<String>,
        slug: Option<String>,
        logo: Option<Option<String>>,
        metadata: Option<Option<serde_json::Value>>,
    ) -> ModelResult<Self> {
        let mut active: ActiveModel = self.clone().into();
        if let Some(n) = name {
            active.name = Set(n);
        }
        if let Some(s) = slug {
            active.slug = Set(normalize_slug(&s));
        }
        if let Some(l) = logo {
            active.logo = Set(l);
        }
        if let Some(m) = metadata {
            active.metadata = Set(m);
        }
        Ok(active.update(db).await?)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// ② ActiveModel 行为与钩子
// ─────────────────────────────────────────────────────────────────────────────
impl ActiveModel {}

// ─────────────────────────────────────────────────────────────────────────────
// ③ 集合级查询与操作 (Entity)
// ─────────────────────────────────────────────────────────────────────────────
impl Entity {
    /// 创建新组织（内部强制归一化 `slug`）
    pub async fn create_organization(
        db: &impl ConnectionTrait,
        name: &str,
        slug: &str,
        logo: Option<String>,
        metadata: Option<serde_json::Value>,
    ) -> ModelResult<Model> {
        let active = ActiveModel {
            name: Set(name.trim().to_string()),
            slug: Set(normalize_slug(slug)),
            logo: Set(logo),
            metadata: Set(metadata),
            ..Default::default()
        };
        Ok(Self::insert(active).exec_with_returning(db).await?)
    }

    /// 根据 ID 查找组织
    pub async fn find_by_id(db: &impl ConnectionTrait, id: Uuid) -> ModelResult<Option<Model>> {
        Ok(Self::find().filter(Column::Id.eq(id)).one(db).await?)
    }

    /// 根据 Slug 查找组织（大小写无关，命中 `LOWER(slug)` 唯一索引）
    pub async fn find_by_slug(db: &impl ConnectionTrait, slug: &str) -> ModelResult<Option<Model>> {
        use sea_orm::sea_query::{Expr, ExprTrait};

        let normalized = normalize_slug(slug);
        Ok(Self::find()
            .filter(Func::lower(Expr::col(Column::Slug)).eq(normalized))
            .one(db)
            .await?)
    }

    /// 查找指定用户加入的所有组织列表（确定性排序）
    pub async fn find_user_organizations(db: &impl ConnectionTrait, user_id: Uuid) -> ModelResult<Vec<Model>> {
        Ok(Self::find()
            .inner_join(super::_entities::member::Entity)
            .filter(super::_entities::member::Column::UserId.eq(user_id))
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .all(db)
            .await?)
    }

    /// 删除指定组织
    pub async fn delete_organization(db: &impl ConnectionTrait, id: Uuid) -> ModelResult<bool> {
        let res = Self::delete_many().filter(Column::Id.eq(id)).exec(db).await?;
        Ok(res.rows_affected > 0)
    }

    /// 创建新组织并将创建者原子加入为 owner + 激活当前会话
    pub async fn create_with_owner(
        db: &DatabaseConnection,
        user: &super::user::Model,
        session: &super::session::Model,
        name: &str,
        slug: &str,
        logo: Option<String>,
        metadata: Option<serde_json::Value>,
    ) -> crate::errors::AppResult<Model> {
        use crate::{common::consts::auth::ROLE_OWNER, errors::AppError};

        let slug_norm = normalize_slug(slug);
        let name_owned = name.trim().to_string();
        let user_id = user.id;
        let session_model = session.clone();

        db.transaction_async(async move |txn| {
            if Self::find_by_slug(txn, &slug_norm).await?.is_some() {
                return Err(AppError::conflict("Organization slug already exists"));
            }
            let org = Self::create_organization(txn, &name_owned, &slug_norm, logo, metadata)
                .await
                .map_err(|e| {
                    if AppError::is_model_unique_violation(&e) {
                        AppError::conflict("Organization slug already exists")
                    } else {
                        AppError::from(e)
                    }
                })?;
            super::member::Entity::create_member(txn, org.id, user_id, ROLE_OWNER).await?;
            session_model.set_active_organization(txn, Some(org.id)).await?;
            Ok(org)
        })
        .await
        .map_err(AppError::from)
    }

    /// 校验 owner/admin 权限并更新组织资料（归一化 slug、三态置空、映射唯一键 409）
    #[allow(clippy::too_many_arguments)]
    pub async fn update_with_auth(
        db: &DatabaseConnection,
        user_id: Uuid,
        org_id: Uuid,
        name: Option<String>,
        slug: Option<String>,
        logo: Option<Option<String>>,
        metadata: Option<Option<serde_json::Value>>,
    ) -> crate::errors::AppResult<Model> {
        use crate::errors::AppError;

        super::membership::Membership::load(db, org_id, user_id)
            .await?
            .require_owner_or_admin("Only owner or admin can update organization")?;
        let org = Self::find_by_id(db, org_id)
            .await?
            .ok_or_else(|| AppError::not_found("Organization not found"))?;
        if let Some(ref s) = slug {
            let norm = normalize_slug(s);
            if norm != normalize_slug(&org.slug) && Self::find_by_slug(db, &norm).await?.is_some() {
                return Err(AppError::conflict("Organization slug already exists"));
            }
        }
        org.update_info(db, name, slug, logo, metadata).await.map_err(|e| {
            if AppError::is_model_unique_violation(&e) {
                AppError::conflict("Organization slug already exists")
            } else {
                AppError::from(e)
            }
        })
    }

    /// 校验 owner 权限并删除组织
    pub async fn delete_with_auth(
        db: &impl ConnectionTrait,
        user_id: Uuid,
        org_id: Uuid,
    ) -> crate::errors::AppResult<()> {
        super::membership::Membership::load(db, org_id, user_id)
            .await?
            .require_owner("Only owner can delete organization")?;
        Self::delete_organization(db, org_id).await?;
        Ok(())
    }

    /// 获取完整组织详情（校验成员归属，slug 自动归一化）
    pub async fn get_full_with_auth(
        db: &impl ConnectionTrait,
        user_id: Uuid,
        current_session: &super::session::Model,
        org_id: Option<&str>,
        org_slug: Option<&str>,
    ) -> crate::errors::AppResult<crate::dtos::auth::FullOrganizationResource> {
        use crate::{
            dtos::auth::{
                FullOrganizationResource, InvitationResource, MemberResource, OrganizationResource, UserResource,
            },
            errors::AppError,
        };

        let org = if let Some(id_str) = org_id {
            let parsed = AppError::parse_uuid(id_str, "organizationId")?;
            Self::find_by_id(db, parsed).await?
        } else if let Some(slug) = org_slug {
            Self::find_by_slug(db, slug).await?
        } else if let Some(active_id) = current_session.active_organization_id {
            Self::find_by_id(db, active_id).await?
        } else {
            return Err(AppError::bad_request("Missing organizationId or active organization"));
        }
        .ok_or_else(|| AppError::not_found("Organization not found"))?;

        super::membership::Membership::load(db, org.id, user_id).await?;

        let members = super::member::Entity::find_org_members_with_user(db, org.id)
            .await?
            .into_iter()
            .map(|(m, u)| {
                let mut res = MemberResource::from(m);
                res.user = u.map(UserResource::from);
                res
            })
            .collect();
        let invitations = super::invitation::Entity::find_pending_by_org(db, org.id)
            .await?
            .into_iter()
            .map(InvitationResource::from)
            .collect();

        Ok(FullOrganizationResource {
            organization: OrganizationResource::from(org),
            members,
            invitations,
        })
    }

    /// 切换或清空当前会话的活跃组织
    pub async fn set_active_with_auth(
        db: &impl ConnectionTrait,
        user_id: Uuid,
        current_session: &super::session::Model,
        org_id_raw: Option<&str>,
    ) -> crate::errors::AppResult<Option<Model>> {
        use crate::errors::AppError;

        let Some(raw) = org_id_raw.map(str::trim).filter(|s| !s.is_empty()) else {
            current_session.set_active_organization(db, None).await?;
            return Ok(None);
        };
        let org_id = AppError::parse_uuid(raw, "organizationId")?;
        let org = Self::find_by_id(db, org_id)
            .await?
            .ok_or_else(|| AppError::not_found("Organization not found"))?;
        super::membership::Membership::load(db, org.id, user_id).await?;
        current_session.set_active_organization(db, Some(org.id)).await?;
        Ok(Some(org))
    }
}
