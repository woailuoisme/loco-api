use chrono::Utc;
use loco_rs::prelude::*;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, EntityTrait, IntoActiveModel, QueryFilter,
};
use uuid::Uuid;

pub use super::_entities::account::{ActiveModel, Column, Entity, Model};
pub type Account = Entity;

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

/// 在阻塞线程池执行 Argon2id 哈希，避免阻塞 Tokio 工作线程
async fn hash_password_blocking(raw_password: String) -> ModelResult<String> {
    tokio::task::spawn_blocking(move || loco_rs::hash::hash_password(&raw_password))
        .await
        .map_err(|e| ModelError::Any(e.into()))?
        .map_err(|e| ModelError::Any(e.into()))
}

/// 在阻塞线程池执行 Argon2id 校验，避免阻塞 Tokio 工作线程
async fn verify_password_blocking(raw_password: String, hash: String) -> bool {
    tokio::task::spawn_blocking(move || loco_rs::hash::verify_password(&raw_password, &hash))
        .await
        .unwrap_or(false)
}

// ─────────────────────────────────────────────────────────────────────────────
// ① 单实例读写方法 (Model)
// ─────────────────────────────────────────────────────────────────────────────
impl Model {
    /// 异步校验密码哈希是否匹配（Argon2id 在 `spawn_blocking` 线程执行）
    pub async fn verify_password(&self, raw_password: &str) -> bool {
        let Some(hash) = self.password.clone() else {
            return false;
        };
        verify_password_blocking(raw_password.to_string(), hash).await
    }

    /// 更新密码凭据（消费式 `ActiveModel` 转移 + `spawn_blocking` 哈希）
    pub async fn update_password<C>(&self, db: &C, new_raw_password: &str) -> ModelResult<Self>
    where
        C: ConnectionTrait,
    {
        let hashed = hash_password_blocking(new_raw_password.to_string()).await?;
        let mut active = self.clone().into_active_model();
        active.password = Set(Some(hashed));
        Ok(active.update(db).await?)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// ② ActiveModel 钩子与字段行为
// ─────────────────────────────────────────────────────────────────────────────
impl ActiveModel {
    /// 设置密码哈希（消费式状态转换）
    pub async fn set_password_and_save<C>(mut self, db: &C, new_raw_password: &str) -> ModelResult<Model>
    where
        C: ConnectionTrait,
    {
        let hashed = hash_password_blocking(new_raw_password.to_string()).await?;
        self.password = Set(Some(hashed));
        Ok(self.update(db).await?)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// ③ 集合级查询与创建 (Entity)
// ─────────────────────────────────────────────────────────────────────────────
impl Entity {
    /// 查找特定 Provider 下指定 account_id 的账号凭据
    pub async fn find_by_provider_and_account(
        db: &impl ConnectionTrait,
        provider_id: &str,
        account_id: &str,
    ) -> ModelResult<Option<Model>> {
        Ok(Self::find()
            .filter(Column::ProviderId.eq(provider_id))
            .filter(Column::AccountId.eq(account_id))
            .one(db)
            .await?)
    }

    /// 查找用户的密码凭据（provider_id = "credential"）
    pub async fn find_credential_by_user(db: &impl ConnectionTrait, user_id: Uuid) -> ModelResult<Option<Model>> {
        Ok(Self::find()
            .filter(Column::UserId.eq(user_id))
            .filter(Column::ProviderId.eq("credential"))
            .one(db)
            .await?)
    }

    /// 为用户创建密码凭据 (provider_id = "credential")
    pub async fn create_credential<C>(db: &C, user_id: Uuid, account_id: &str, raw_password: &str) -> ModelResult<Model>
    where
        C: ConnectionTrait,
    {
        let hashed = hash_password_blocking(raw_password.to_string()).await?;
        let active = ActiveModel {
            user_id: Set(user_id),
            account_id: Set(account_id.to_string()),
            provider_id: Set("credential".to_string()),
            password: Set(Some(hashed)),
            access_token: Set(None),
            refresh_token: Set(None),
            id_token: Set(None),
            access_token_expires_at: Set(None),
            refresh_token_expires_at: Set(None),
            scope: Set(None),
            ..Default::default()
        };
        Ok(active.insert(db).await?)
    }

    /// 为用户创建第三方 OAuth / OIDC 账号绑定记录
    pub async fn create_oauth_account(
        db: &impl ConnectionTrait,
        user_id: Uuid,
        provider_id: &str,
        account_id: &str,
        access_token: Option<&str>,
        id_token: Option<&str>,
    ) -> ModelResult<Model> {
        let active = ActiveModel {
            user_id: Set(user_id),
            account_id: Set(account_id.to_string()),
            provider_id: Set(provider_id.to_string()),
            password: Set(None),
            access_token: Set(access_token.map(str::to_string)),
            refresh_token: Set(None),
            id_token: Set(id_token.map(str::to_string)),
            access_token_expires_at: Set(None),
            refresh_token_expires_at: Set(None),
            scope: Set(None),
            ..Default::default()
        };
        Ok(active.insert(db).await?)
    }

    /// 删除指定用户的所有关联账号凭据
    pub async fn delete_by_user(db: &impl ConnectionTrait, user_id: Uuid) -> ModelResult<u64> {
        let res = Self::delete_many().filter(Column::UserId.eq(user_id)).exec(db).await?;
        Ok(res.rows_affected)
    }

    /// 对缺失账号或不可登录凭据执行等耗时 Argon2 假校验，消除登录时序枚举侧信道
    pub async fn dummy_verify_password(raw_password: &str) {
        static DUMMY_HASH: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
            loco_rs::hash::hash_password("__dummy_constant_time_secret__").unwrap_or_else(|_| {
                "$argon2id$v=19$m=19456,t=2,p=1$AAAAAAAAAAAAAAAAAAAAAA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
                    .to_string()
            })
        });
        let _ = verify_password_blocking(raw_password.to_string(), DUMMY_HASH.clone()).await;
    }
}
