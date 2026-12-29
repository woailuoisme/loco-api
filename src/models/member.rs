use chrono::Utc;
use loco_rs::model::ModelResult;
use sea_orm::{ActiveValue::Set, ColumnTrait, QueryFilter, QueryOrder, QuerySelect, entity::prelude::*};
use uuid::Uuid;

use crate::common::consts::auth::ROLE_OWNER;

pub use super::_entities::member::{ActiveModel, Column, Entity, Model};
pub type Member = Entity;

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
    /// 更新组织成员角色
    pub async fn update_role(&self, db: &impl ConnectionTrait, new_role: &str) -> ModelResult<Self> {
        let mut active: ActiveModel = self.clone().into();
        active.role = Set(new_role.to_string());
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
    /// 创建组织成员
    pub async fn create_member(
        db: &impl ConnectionTrait,
        organization_id: Uuid,
        user_id: Uuid,
        role: &str,
    ) -> ModelResult<Model> {
        let active = ActiveModel {
            organization_id: Set(organization_id),
            user_id: Set(user_id),
            role: Set(role.to_string()),
            ..Default::default()
        };
        Ok(Self::insert(active).exec_with_returning(db).await?)
    }

    /// 根据 ID 查找成员
    pub async fn find_by_id(db: &impl ConnectionTrait, id: Uuid) -> ModelResult<Option<Model>> {
        Ok(Self::find().filter(Column::Id.eq(id)).one(db).await?)
    }

    /// 根据 ID 加排他行锁查询成员（须在事务内调用，防 TOCTOU 权限竞态）
    pub async fn find_by_id_for_update(db: &impl ConnectionTrait, id: Uuid) -> ModelResult<Option<Model>> {
        Ok(Self::find().filter(Column::Id.eq(id)).lock_exclusive().one(db).await?)
    }

    /// 根据组织 ID 与用户 ID 查找成员
    pub async fn find_by_org_and_user(
        db: &impl ConnectionTrait,
        organization_id: Uuid,
        user_id: Uuid,
    ) -> ModelResult<Option<Model>> {
        Ok(Self::find()
            .filter(Column::OrganizationId.eq(organization_id))
            .filter(Column::UserId.eq(user_id))
            .one(db)
            .await?)
    }

    /// 根据组织 ID 与用户 ID 加排他行锁查询成员（须在事务内调用）
    pub async fn find_by_org_and_user_for_update(
        db: &impl ConnectionTrait,
        organization_id: Uuid,
        user_id: Uuid,
    ) -> ModelResult<Option<Model>> {
        Ok(Self::find()
            .filter(Column::OrganizationId.eq(organization_id))
            .filter(Column::UserId.eq(user_id))
            .lock_exclusive()
            .one(db)
            .await?)
    }

    /// 支持按用户 ID、成员 ID 或邮箱查找组织成员
    pub async fn find_by_org_and_user_or_email(
        db: &impl ConnectionTrait,
        organization_id: Uuid,
        user_id_or_email: &str,
    ) -> ModelResult<Option<Model>> {
        if user_id_or_email.contains('@') {
            if let Some(u) = super::user::Entity::find_by_email(db, user_id_or_email).await? {
                return Self::find_by_org_and_user(db, organization_id, u.id).await;
            }
            return Ok(None);
        }
        let Ok(target_uuid) = Uuid::parse_str(user_id_or_email.trim()) else {
            return Ok(None);
        };
        if let Some(m) = Self::find_by_id(db, target_uuid).await?
            && m.organization_id == organization_id
        {
            return Ok(Some(m));
        }
        Self::find_by_org_and_user(db, organization_id, target_uuid).await
    }

    /// 获取组织下所有成员及关联用户
    pub async fn find_org_members_with_user(
        db: &impl ConnectionTrait,
        organization_id: Uuid,
    ) -> ModelResult<Vec<(Model, Option<super::_entities::user::Model>)>> {
        Ok(Self::find()
            .filter(Column::OrganizationId.eq(organization_id))
            .find_also_related(super::_entities::user::Entity)
            .order_by_asc(Column::CreatedAt)
            .order_by_asc(Column::Id)
            .all(db)
            .await?)
    }

    /// 在事务内以 `FOR UPDATE` 锁定并统计组织内所有者 (owner) 人数（仅选 `id` 列减小传输）
    pub async fn count_org_owners_for_update(db: &impl ConnectionTrait, organization_id: Uuid) -> ModelResult<usize> {
        let owner_ids: Vec<Uuid> = Self::find()
            .select_only()
            .column(Column::Id)
            .filter(Column::OrganizationId.eq(organization_id))
            .filter(Column::Role.eq(ROLE_OWNER))
            .lock_exclusive()
            .into_tuple()
            .all(db)
            .await?;
        Ok(owner_ids.len())
    }

    /// 删除指定成员
    pub async fn delete_member(db: &impl ConnectionTrait, id: Uuid) -> ModelResult<bool> {
        let res = Self::delete_many().filter(Column::Id.eq(id)).exec(db).await?;
        Ok(res.rows_affected > 0)
    }

    /// 校验组织角色白名单（`owner`/`admin`/`member`）
    fn validate_org_role(role: &str) -> crate::errors::AppResult<&'static str> {
        use crate::common::consts::auth::{ROLE_ADMIN, ROLE_MEMBER, ROLE_OWNER};
        match role.trim().to_ascii_lowercase().as_str() {
            ROLE_OWNER => Ok(ROLE_OWNER),
            ROLE_ADMIN => Ok(ROLE_ADMIN),
            ROLE_MEMBER => Ok(ROLE_MEMBER),
            _ => Err(crate::errors::AppError::bad_request(
                "Invalid role, must be owner, admin, or member",
            )),
        }
    }

    /// 邀请成员加入组织（owner/admin 才可操作；清理过期 pending 后原子创建）
    pub async fn invite_with_auth(
        db: &DatabaseConnection,
        inviter_id: Uuid,
        org_id: Uuid,
        email: &str,
        role: &str,
    ) -> crate::errors::AppResult<super::invitation::Model> {
        use crate::{
            common::consts::auth::{INVITATION_EXPIRES_SECS, ROLE_OWNER},
            errors::AppError,
        };

        let normalized_role = Self::validate_org_role(role)?;
        let email_owned = email.trim().to_lowercase();

        db.transaction_async(async move |txn| {
            let membership = super::membership::Membership::load(txn, org_id, inviter_id)
                .await?
                .require_owner_or_admin("Only owner or admin can invite members")?;
            if normalized_role == ROLE_OWNER && !membership.is_owner() {
                return Err(AppError::forbidden("Only owner can invite another owner"));
            }
            if let Some(existing_user) = super::user::Entity::find_by_email(txn, &email_owned).await?
                && Self::find_by_org_and_user(txn, org_id, existing_user.id)
                    .await?
                    .is_some()
            {
                return Err(AppError::conflict("User is already a member of this organization"));
            }
            super::invitation::Entity::create_invitation(
                txn,
                org_id,
                &email_owned,
                normalized_role,
                Some(inviter_id),
                INVITATION_EXPIRES_SECS,
            )
            .await
            .map_err(|e| {
                if AppError::is_model_unique_violation(&e) {
                    AppError::conflict("A pending invitation already exists for this email")
                } else {
                    AppError::from(e)
                }
            })
        })
        .await
        .map_err(AppError::from)
    }

    /// 接受邀请（单事务 + `FOR UPDATE` 行锁 + `WHERE status = 'pending'` 原子流转）
    pub async fn accept_invitation_tx(
        db: &DatabaseConnection,
        user: &super::user::Model,
        invitation_id: Uuid,
    ) -> crate::errors::AppResult<Model> {
        use crate::{common::consts::auth::INVITATION_STATUS_ACCEPTED, errors::AppError};

        let user_id = user.id;
        let user_email = user.email.to_lowercase();

        db.transaction_async(async move |txn| {
            let inv = super::invitation::Entity::find_by_id_for_update(txn, invitation_id)
                .await?
                .ok_or_else(|| AppError::not_found("Invitation not found"))?;
            if inv.status != crate::common::consts::auth::INVITATION_STATUS_PENDING {
                return Err(AppError::conflict("Invitation is no longer pending"));
            }
            if inv.is_expired() {
                return Err(AppError::bad_request("Invitation has expired"));
            }
            if inv.email.to_lowercase() != user_email {
                return Err(AppError::forbidden("This invitation is not addressed to your email"));
            }
            if !super::invitation::Entity::transition_pending_status(txn, inv.id, INVITATION_STATUS_ACCEPTED).await? {
                return Err(AppError::conflict("Invitation was already processed"));
            }
            Self::create_member(txn, inv.organization_id, user_id, &inv.role)
                .await
                .map_err(|e| {
                    if AppError::is_model_unique_violation(&e) {
                        AppError::conflict("Already a member of this organization")
                    } else {
                        AppError::from(e)
                    }
                })
        })
        .await
        .map_err(AppError::from)
    }

    /// 拒绝邀请（事务 + 原子流转守卫）
    pub async fn reject_invitation_tx(
        db: &DatabaseConnection,
        user_email: &str,
        invitation_id: Uuid,
    ) -> crate::errors::AppResult<()> {
        use crate::{
            common::consts::auth::{INVITATION_STATUS_PENDING, INVITATION_STATUS_REJECTED},
            errors::AppError,
        };

        let email_lower = user_email.to_lowercase();
        db.transaction_async(async move |txn| {
            let inv = super::invitation::Entity::find_by_id_for_update(txn, invitation_id)
                .await?
                .ok_or_else(|| AppError::not_found("Invitation not found"))?;
            if inv.status != INVITATION_STATUS_PENDING {
                return Err(AppError::conflict("Invitation is no longer pending"));
            }
            if inv.email.to_lowercase() != email_lower {
                return Err(AppError::forbidden("This invitation is not addressed to your email"));
            }
            if !super::invitation::Entity::transition_pending_status(txn, inv.id, INVITATION_STATUS_REJECTED).await? {
                return Err(AppError::conflict("Invitation was already processed"));
            }
            Ok(())
        })
        .await
        .map_err(AppError::from)
    }

    /// 撤销邀请（事务 + 原子流转守卫）
    pub async fn cancel_invitation_tx(
        db: &DatabaseConnection,
        actor_id: Uuid,
        invitation_id: Uuid,
    ) -> crate::errors::AppResult<()> {
        use crate::{
            common::consts::auth::{INVITATION_STATUS_CANCELED, INVITATION_STATUS_PENDING},
            errors::AppError,
        };

        db.transaction_async(async move |txn| {
            let inv = super::invitation::Entity::find_by_id_for_update(txn, invitation_id)
                .await?
                .ok_or_else(|| AppError::not_found("Invitation not found"))?;
            if inv.status != INVITATION_STATUS_PENDING {
                return Err(AppError::conflict("Invitation is no longer pending"));
            }
            let membership = super::membership::Membership::load(txn, inv.organization_id, actor_id).await?;
            let is_inviter = inv.inviter_id == Some(actor_id);
            if !membership.is_owner_or_admin() && !is_inviter {
                return Err(AppError::forbidden("Insufficient permission to cancel invitation"));
            }
            if !super::invitation::Entity::transition_pending_status(txn, inv.id, INVITATION_STATUS_CANCELED).await? {
                return Err(AppError::conflict("Invitation was already processed"));
            }
            Ok(())
        })
        .await
        .map_err(AppError::from)
    }

    /// 移除成员（单事务内同时锁定操作者、目标成员与 owner 列表，彻底消除 TOCTOU）
    pub async fn remove_member_tx(
        db: &DatabaseConnection,
        actor_id: Uuid,
        org_id: Uuid,
        target_member_or_email: &str,
    ) -> crate::errors::AppResult<()> {
        use crate::errors::AppError;

        let target_hint = target_member_or_email.to_string();
        db.transaction_async(async move |txn| {
            let actor = Self::find_by_org_and_user_for_update(txn, org_id, actor_id)
                .await?
                .ok_or_else(|| AppError::forbidden("You are not a member of this organization"))?;
            let actor_membership = super::membership::Membership { member: actor };
            actor_membership
                .clone()
                .require_owner_or_admin("Only owner or admin can remove members")?;

            let target_lookup = Self::find_by_org_and_user_or_email(txn, org_id, &target_hint)
                .await?
                .ok_or_else(|| AppError::not_found("Member not found"))?;
            let target = Self::find_by_id_for_update(txn, target_lookup.id)
                .await?
                .ok_or_else(|| AppError::not_found("Member not found"))?;

            if target.role == ROLE_OWNER {
                if !actor_membership.is_owner() {
                    return Err(AppError::forbidden("Only owner can remove another owner"));
                }
                if Self::count_org_owners_for_update(txn, org_id).await? <= 1 {
                    return Err(AppError::bad_request("Cannot remove the last owner"));
                }
            }
            Self::delete_member(txn, target.id).await?;
            Ok(())
        })
        .await
        .map_err(AppError::from)
    }

    /// 变更成员角色（单事务内锁行，消除 TOCTOU 与清零最后一个 owner）
    pub async fn update_member_role_tx(
        db: &DatabaseConnection,
        actor_id: Uuid,
        org_id: Uuid,
        target_id_raw: &str,
        new_role: &str,
    ) -> crate::errors::AppResult<Model> {
        use crate::errors::AppError;

        let normalized_role = Self::validate_org_role(new_role)?;
        let target_lookup = target_id_raw.to_string();

        db.transaction_async(async move |txn| {
            let actor = Self::find_by_org_and_user_for_update(txn, org_id, actor_id)
                .await?
                .ok_or_else(|| AppError::forbidden("You are not a member of this organization"))?;
            let actor_membership = super::membership::Membership { member: actor };
            actor_membership
                .clone()
                .require_owner_or_admin("Only owner or admin can update member roles")?;

            let found = Self::find_by_org_and_user_or_email(txn, org_id, &target_lookup)
                .await?
                .ok_or_else(|| AppError::not_found("Member not found"))?;
            let target = Self::find_by_id_for_update(txn, found.id)
                .await?
                .ok_or_else(|| AppError::not_found("Member not found"))?;

            if (target.role == ROLE_OWNER || normalized_role == ROLE_OWNER) && !actor_membership.is_owner() {
                return Err(AppError::forbidden("Only owner can assign or revoke owner role"));
            }
            if target.role == ROLE_OWNER
                && normalized_role != ROLE_OWNER
                && Self::count_org_owners_for_update(txn, org_id).await? <= 1
            {
                return Err(AppError::bad_request("Cannot demote the last owner"));
            }
            Ok(target.update_role(txn, normalized_role).await?)
        })
        .await
        .map_err(AppError::from)
    }

    /// 主动退出组织（单事务内锁行，禁止最后一个 owner 退出）
    pub async fn leave_organization_tx(
        db: &DatabaseConnection,
        user_id: Uuid,
        org_id: Uuid,
    ) -> crate::errors::AppResult<()> {
        use crate::errors::AppError;

        db.transaction_async(async move |txn| {
            let member = Self::find_by_org_and_user_for_update(txn, org_id, user_id)
                .await?
                .ok_or_else(|| AppError::forbidden("You are not a member of this organization"))?;
            if member.role == ROLE_OWNER && Self::count_org_owners_for_update(txn, org_id).await? <= 1 {
                return Err(AppError::bad_request("Cannot leave organization as the last owner"));
            }
            Self::delete_member(txn, member.id).await?;
            Ok(())
        })
        .await
        .map_err(AppError::from)
    }
}
