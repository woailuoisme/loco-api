pub use super::_entities::verification::{ActiveModel, Column, Entity, Model};
use chrono::{Duration, Utc};
use loco_rs::model::ModelResult;
use sea_orm::{QueryFilter, Set, entity::prelude::*};
use uuid::Uuid;

use crate::common::{
    config::sha256_hex,
    consts::auth::{OTP_LOCKOUT_SECS, OTP_MAX_ATTEMPTS},
};

pub type Verification = Entity;

/// 计算字符串对应的确定性 64-bit 咨询锁键（用于串行化同一 identifier 的 OTP 操作）
fn advisory_lock_key(identifier: &str) -> i64 {
    let hex = sha256_hex(identifier);
    i64::from_str_radix(&hex[..15], 16).unwrap_or(0)
}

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

// ① 单实例读写
impl Model {
    /// 检查该凭据是否已过期（`expires_at <= now` 与查询 `ExpiresAt.gt(now)` 边界严格一致）
    #[must_use]
    pub fn is_expired(&self) -> bool {
        self.expires_at <= Utc::now()
    }

    /// 原子消费并删除当前未过期的验证凭据（复核 `expires_at > now`，防过期竞态与重放）
    pub async fn consume(&self, db: &impl ConnectionTrait) -> ModelResult<bool> {
        let res = Entity::delete_many()
            .filter(Column::Id.eq(self.id))
            .filter(Column::ExpiresAt.gt(Utc::now()))
            .exec(db)
            .await?;
        Ok(res.rows_affected > 0)
    }
}

// ② 钩子行为与生命周期
impl ActiveModel {}

// ③ 集合查询与管理
impl Entity {
    /// 对敏感验证值（OTP、2FA Challenge Token）执行 SHA-256 哈希
    #[must_use]
    pub fn hash_value(raw: &str) -> String {
        sha256_hex(raw.trim())
    }

    /// 在当前事务内获取按 `identifier` 作用域隔离的 PostgreSQL 咨询锁
    pub async fn lock_identifier(db: &impl ConnectionTrait, identifier: &str) -> ModelResult<()> {
        let key = advisory_lock_key(identifier);
        db.execute_unprepared(&format!("SELECT pg_advisory_xact_lock({key})"))
            .await?;
        Ok(())
    }

    /// 根据唯一 identifier 查找有效且未过期的凭据
    pub async fn find_valid_by_identifier(db: &impl ConnectionTrait, identifier: &str) -> ModelResult<Option<Model>> {
        Ok(Self::find()
            .filter(Column::Identifier.eq(identifier))
            .filter(Column::ExpiresAt.gt(Utc::now()))
            .one(db)
            .await?)
    }

    /// 在事务中原子替换指定 identifier 的验证凭据（防并发双写留下多条有效 OTP）
    pub async fn create_record(
        db: &impl ConnectionTrait,
        identifier: &str,
        value: &str,
        expires_in_seconds: i64,
    ) -> ModelResult<Model> {
        Self::delete_many()
            .filter(Column::Identifier.eq(identifier))
            .exec(db)
            .await?;

        let now = Utc::now();
        let expires_at = now + Duration::seconds(expires_in_seconds);

        let active = ActiveModel {
            identifier: Set(identifier.to_string()),
            value: Set(value.to_string()),
            expires_at: Set(expires_at.into()),
            ..Default::default()
        };

        Ok(active.insert(db).await?)
    }

    /// 原子创建**哈希值**记录（用于 OTP / 2FA Challenge，数据库绝不存明文令牌）
    pub async fn create_hashed_record(
        db: &impl ConnectionTrait,
        identifier: &str,
        raw_value: &str,
        expires_in_seconds: i64,
    ) -> ModelResult<Model> {
        Self::create_record(db, identifier, &Self::hash_value(raw_value), expires_in_seconds).await
    }

    /// 查找有效且未过期的验证记录
    pub async fn find_valid(db: &impl ConnectionTrait, identifier: &str, value: &str) -> ModelResult<Option<Model>> {
        Ok(Self::find()
            .filter(Column::Identifier.eq(identifier))
            .filter(Column::Value.eq(value))
            .filter(Column::ExpiresAt.gt(Utc::now()))
            .one(db)
            .await?)
    }

    /// 校验明文值有效性（不消耗记录，内部按 SHA-256 哈希比对）
    pub async fn peek_valid_hashed(db: &impl ConnectionTrait, identifier: &str, raw_value: &str) -> ModelResult<bool> {
        Ok(Self::find_valid(db, identifier, &Self::hash_value(raw_value))
            .await?
            .is_some())
    }

    /// 原子校验并消费哈希记录（单条 DELETE，防重放）
    pub async fn consume_hashed(db: &impl ConnectionTrait, identifier: &str, raw_value: &str) -> ModelResult<bool> {
        let hashed = Self::hash_value(raw_value);
        let res = Self::delete_many()
            .filter(Column::Identifier.eq(identifier))
            .filter(Column::Value.eq(hashed))
            .filter(Column::ExpiresAt.gt(Utc::now()))
            .exec(db)
            .await?;
        Ok(res.rows_affected > 0)
    }

    /// 在指定 identifier 上按事务串行化追加一次 OTP 失败记录并返回是否已触发锁定
    pub async fn record_otp_failure(db: &impl ConnectionTrait, identifier: &str) -> ModelResult<bool> {
        let now = Utc::now();
        let expires_at = now + Duration::seconds(OTP_LOCKOUT_SECS);
        let fail_key = format!("otp-fail:{identifier}");

        let active = ActiveModel {
            identifier: Set(fail_key.clone()),
            value: Set("1".to_string()),
            expires_at: Set(expires_at.into()),
            ..Default::default()
        };
        active.insert(db).await?;

        let count = Self::find()
            .filter(Column::Identifier.eq(&fail_key))
            .filter(Column::ExpiresAt.gt(now))
            .count(db)
            .await?;

        let locked = count >= OTP_MAX_ATTEMPTS;
        if locked {
            tracing::warn!(identifier = %identifier, attempts = count, "OTP attempt limit reached, locked");
        }
        Ok(locked)
    }

    /// OTP 是否处于锁定状态（窗口期内失败次数达上限）
    pub async fn otp_is_locked(db: &impl ConnectionTrait, identifier: &str) -> ModelResult<bool> {
        let fail_key = format!("otp-fail:{identifier}");
        let count = Self::find()
            .filter(Column::Identifier.eq(&fail_key))
            .filter(Column::ExpiresAt.gt(Utc::now()))
            .count(db)
            .await?;
        Ok(count >= OTP_MAX_ATTEMPTS)
    }

    /// 清除指定 OTP 目标的失败尝试计数
    pub async fn clear_otp_failures(db: &impl ConnectionTrait, identifier: &str) -> ModelResult<()> {
        let fail_key = format!("otp-fail:{identifier}");
        Self::delete_many()
            .filter(Column::Identifier.eq(&fail_key))
            .exec(db)
            .await?;
        Ok(())
    }

    /// 清理所有过期失效的凭据（包括 OTP、失败计数、OAuth State 与 2FA Challenge）
    pub async fn clean_expired(db: &impl ConnectionTrait) -> ModelResult<u64> {
        let res = Self::delete_many()
            .filter(Column::ExpiresAt.lte(Utc::now()))
            .exec(db)
            .await?;
        Ok(res.rows_affected)
    }

    /// 根据 identifier 精确删除验证记录（例如发信失败回滚）
    pub async fn delete_by_identifier(db: &impl ConnectionTrait, identifier: &str) -> ModelResult<u64> {
        let res = Self::delete_many()
            .filter(Column::Identifier.eq(identifier))
            .exec(db)
            .await?;
        Ok(res.rows_affected)
    }
}
