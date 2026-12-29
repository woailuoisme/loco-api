use chrono::Utc;
use loco_rs::model::ModelResult;
use sea_orm::{ActiveValue::Set, ColumnTrait, QueryFilter, QueryOrder, QuerySelect, entity::prelude::*};
use uuid::Uuid;

use crate::common::consts::auth::INVITATION_STATUS_PENDING;

pub use super::_entities::invitation::{ActiveModel, Column, Entity, Model};
pub type Invitation = Entity;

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
// ① 单实例领域逻辑 (Model)
// ─────────────────────────────────────────────────────────────────────────────
impl Model {
    /// 检查邀请是否已过期（`expires_at <= now` 与查询边界严格一致）
    #[must_use]
    pub fn is_expired(&self) -> bool {
        self.expires_at <= Utc::now()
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
    /// 创建邀请（自动清理同组织同邮箱已过期的 `pending` 邀请，解除 partial 唯一索引死锁）
    pub async fn create_invitation(
        db: &impl ConnectionTrait,
        organization_id: Uuid,
        email: &str,
        role: &str,
        inviter_id: Option<Uuid>,
        expires_in_secs: i64,
    ) -> ModelResult<Model> {
        let now = Utc::now();
        let normalized_email = email.trim().to_lowercase();

        Self::delete_many()
            .filter(Column::OrganizationId.eq(organization_id))
            .filter(Column::Email.eq(&normalized_email))
            .filter(Column::Status.eq(INVITATION_STATUS_PENDING))
            .filter(Column::ExpiresAt.lte(now))
            .exec(db)
            .await?;

        let expires_at = now + chrono::Duration::seconds(expires_in_secs);
        let active = ActiveModel {
            organization_id: Set(organization_id),
            email: Set(normalized_email),
            role: Set(role.to_string()),
            status: Set(INVITATION_STATUS_PENDING.to_string()),
            expires_at: Set(expires_at.into()),
            inviter_id: Set(inviter_id),
            ..Default::default()
        };
        Ok(Self::insert(active).exec_with_returning(db).await?)
    }

    /// 原子流转 `pending` 邀请状态（`WHERE id = $1 AND status = 'pending'`，防并发竞态覆盖）
    pub async fn transition_pending_status(db: &impl ConnectionTrait, id: Uuid, new_status: &str) -> ModelResult<bool> {
        let res = Self::update_many()
            .col_expr(Column::Status, sea_orm::sea_query::Expr::value(new_status))
            .col_expr(Column::UpdatedAt, sea_orm::sea_query::Expr::value(Utc::now()))
            .filter(Column::Id.eq(id))
            .filter(Column::Status.eq(INVITATION_STATUS_PENDING))
            .exec(db)
            .await?;
        Ok(res.rows_affected == 1)
    }

    /// 根据 ID 查找邀请
    pub async fn find_by_id(db: &impl ConnectionTrait, id: Uuid) -> ModelResult<Option<Model>> {
        Ok(Self::find().filter(Column::Id.eq(id)).one(db).await?)
    }

    /// 根据 ID 加排他行锁查询邀请（须在事务内调用）
    pub async fn find_by_id_for_update(db: &impl ConnectionTrait, id: Uuid) -> ModelResult<Option<Model>> {
        Ok(Self::find().filter(Column::Id.eq(id)).lock_exclusive().one(db).await?)
    }

    /// 查询组织内待处理且未过期的邀请（确定性排序）
    pub async fn find_pending_by_org(db: &impl ConnectionTrait, organization_id: Uuid) -> ModelResult<Vec<Model>> {
        Ok(Self::find()
            .filter(Column::OrganizationId.eq(organization_id))
            .filter(Column::Status.eq(INVITATION_STATUS_PENDING))
            .filter(Column::ExpiresAt.gt(Utc::now()))
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .all(db)
            .await?)
    }
}
