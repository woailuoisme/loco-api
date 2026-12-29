pub use super::_entities::two_factor::{ActiveModel, Column, Entity, Model};
use chrono::{Duration, Utc};
use loco_rs::model::{ModelError, ModelResult};
use sea_orm::{QueryFilter, QuerySelect, Set, entity::prelude::*, sea_query::OnConflict};
use uuid::Uuid;

use crate::common::{
    config::sha256_hex,
    consts::auth::{TWO_FACTOR_LOCKOUT_SECS, TWO_FACTOR_MAX_ATTEMPTS},
    utils::code::CodeUtil,
};

pub type TwoFactor = Entity;

/// 原子消耗备用恢复码的结果状态
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupConsumeOutcome {
    Consumed,
    Invalid,
    Locked,
    NotConfigured,
}

/// 备份码哈希（SHA-256 hex，只存哈希不存明文）
fn hash_backup_code(code: &str) -> String {
    sha256_hex(&code.trim().to_ascii_uppercase())
}

/// 备份码列表序列化为哈希 JSONB
fn hash_backup_codes(codes: &[String]) -> ModelResult<serde_json::Value> {
    let hashed: Vec<String> = codes.iter().map(|c| hash_backup_code(c)).collect();
    serde_json::to_value(&hashed).map_err(|e| ModelError::Any(e.into()))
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
    /// 检查该两步验证账号是否处于多次失败锁定状态
    #[must_use]
    pub fn is_locked(&self) -> bool {
        self.locked_until.is_some_and(|until| until > Utc::now())
    }

    /// 反序列化获取当前所有未被使用的备用恢复码哈希列表
    fn backup_code_hashes(&self) -> ModelResult<Vec<String>> {
        serde_json::from_value::<Vec<String>>(self.backup_codes.clone()).map_err(|e| ModelError::Any(e.into()))
    }

    /// 校验用户提交的 6 位 TOTP 动态码，成功时返回命中的时间步编号（供上层防重放去重）
    #[must_use]
    pub fn check_totp_step(&self, code: &str) -> Option<u64> {
        use totp_rs::{Algorithm, Builder as TotpBuilder, Secret};

        let secret = Secret::try_from_base32(&self.secret).ok()?;
        let totp = TotpBuilder::new()
            .with_algorithm(Algorithm::SHA1)
            .with_digits(6)
            .with_skew(1)
            .with_step_duration(30)
            .with_secret(secret)
            .build()
            .ok()?;

        totp.check_current(code)
    }

    /// 校验用户提交的 6 位 TOTP 动态码 (RFC 6238)
    #[must_use]
    pub fn verify_totp_code(&self, code: &str) -> bool {
        self.check_totp_step(code).is_some()
    }

    /// 记录失败校验尝试次数（统一应用侧 `Utc::now()`，且已锁定期间不顺延 `locked_until`）
    pub async fn record_failed_attempt(&self, db: &impl ConnectionTrait) -> ModelResult<()> {
        let now = Utc::now();
        let next_count = self.failed_verification_count.saturating_add(1);
        let mut active: ActiveModel = self.clone().into();
        active.failed_verification_count = Set(next_count);
        if next_count >= TWO_FACTOR_MAX_ATTEMPTS && !self.is_locked() {
            active.locked_until = Set(Some((now + Duration::seconds(TWO_FACTOR_LOCKOUT_SECS)).into()));
        }
        active.updated_at = Set(now.into());
        active.update(db).await?;
        Ok(())
    }

    /// 重置失败计数与锁定状态
    pub async fn reset_failed_attempts(&self, db: &impl ConnectionTrait) -> ModelResult<()> {
        if self.failed_verification_count > 0 || self.locked_until.is_some() {
            let mut active: ActiveModel = self.clone().into();
            active.failed_verification_count = Set(0);
            active.locked_until = Set(None);
            active.update(db).await?;
        }
        Ok(())
    }

    /// 尝试匹配并移除一条备用恢复码（需在持有 `FOR UPDATE` 行锁的事务内调用）
    pub async fn consume_backup_code_in_tx(&self, txn: &impl ConnectionTrait, code: &str) -> ModelResult<bool> {
        let mut codes = self.backup_code_hashes()?;
        let target = hash_backup_code(code);
        let Some(pos) = codes.iter().position(|c| *c == target) else {
            return Ok(false);
        };
        codes.remove(pos);
        let updated_json = serde_json::to_value(&codes).map_err(|e| ModelError::Any(e.into()))?;
        let mut active: ActiveModel = self.clone().into();
        active.backup_codes = Set(updated_json);
        active.failed_verification_count = Set(0);
        active.locked_until = Set(None);
        active.update(txn).await?;
        Ok(true)
    }
}

// ② 钩子行为与生命周期
impl ActiveModel {}

// ③ 集合查询与聚合管理
impl Entity {
    /// 查找用户的 2FA 绑定记录
    pub async fn find_by_user_id(db: &impl ConnectionTrait, user_id: Uuid) -> ModelResult<Option<Model>> {
        Ok(Self::find().filter(Column::UserId.eq(user_id)).one(db).await?)
    }

    /// 以 `FOR UPDATE` 行锁查询用户的 2FA 记录（须在事务内调用）
    pub async fn find_by_user_id_for_update(db: &impl ConnectionTrait, user_id: Uuid) -> ModelResult<Option<Model>> {
        Ok(Self::find()
            .filter(Column::UserId.eq(user_id))
            .lock_exclusive()
            .one(db)
            .await?)
    }

    /// 批量生成高熵随机备用恢复码 (均匀大写无混淆字符集，默认 10 组 × 10 位)
    #[must_use]
    pub fn generate_backup_codes(count: usize) -> Vec<String> {
        (0..count).map(|_| CodeUtil::generate_upper_unambiguous(10)).collect()
    }

    /// 创建或重置**尚未激活**的 2FA 待验证凭据。
    ///
    /// **安全不变量**：若记录已 `verified == true`，绝不覆盖，防止自锁定攻击！
    /// 返回 `Ok(None)` 表示已存在已激活配置。
    pub async fn upsert_pending_if_unverified(
        db: &impl ConnectionTrait,
        user_id: Uuid,
        secret: &str,
        backup_codes: &[String],
    ) -> ModelResult<Option<Model>> {
        let codes_json = hash_backup_codes(backup_codes)?;
        let active = ActiveModel {
            user_id: Set(user_id),
            secret: Set(secret.to_string()),
            backup_codes: Set(codes_json),
            verified: Set(false),
            failed_verification_count: Set(0),
            locked_until: Set(None),
            ..Default::default()
        };

        use sea_orm::sea_query::ExprTrait;

        let res = Self::insert(active)
            .on_conflict(
                OnConflict::column(Column::UserId)
                    .update_columns([
                        Column::Secret,
                        Column::BackupCodes,
                        Column::Verified,
                        Column::FailedVerificationCount,
                        Column::LockedUntil,
                        Column::UpdatedAt,
                    ])
                    .action_and_where(sea_orm::sea_query::Expr::col((Entity, Column::Verified)).eq(false))
                    .to_owned(),
            )
            .exec_with_returning(db)
            .await;

        match res {
            Ok(model) => Ok(Some(model)),
            Err(DbErr::RecordNotInserted) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// 确认并激活 2FA 绑定
    pub async fn confirm_enabled(db: &impl ConnectionTrait, user_id: Uuid) -> ModelResult<Model> {
        let existing = Self::find_by_user_id(db, user_id)
            .await?
            .ok_or(ModelError::EntityNotFound)?;
        let mut active: ActiveModel = existing.into();
        active.verified = Set(true);
        active.failed_verification_count = Set(0);
        active.locked_until = Set(None);
        Ok(active.update(db).await?)
    }

    /// 解绑并彻底清除指定用户的 2FA 记录
    pub async fn disable_for_user(db: &impl ConnectionTrait, user_id: Uuid) -> ModelResult<u64> {
        let res = Self::delete_many().filter(Column::UserId.eq(user_id)).exec(db).await?;
        Ok(res.rows_affected)
    }

    /// 重新生成并覆盖用户的备用码列表
    pub async fn update_backup_codes(
        db: &impl ConnectionTrait,
        user_id: Uuid,
        new_codes: &[String],
    ) -> ModelResult<()> {
        let existing = Self::find_by_user_id(db, user_id)
            .await?
            .ok_or(ModelError::EntityNotFound)?;
        let codes_json = hash_backup_codes(new_codes)?;
        let mut active: ActiveModel = existing.into();
        active.backup_codes = Set(codes_json);
        active.update(db).await?;
        Ok(())
    }

    /// 校验当前用户密码（共用辅助，Argon2 在阻塞线程池执行）
    async fn verify_user_password(
        db: &impl ConnectionTrait,
        user_id: Uuid,
        password: &str,
    ) -> crate::errors::AppResult<()> {
        let account = super::account::Entity::find_credential_by_user(db, user_id)
            .await?
            .ok_or_else(|| crate::errors::AppError::unauthorized("Password authentication required"))?;
        if !account.verify_password(password).await {
            return Err(crate::errors::AppError::invalid_credentials("Invalid password"));
        }
        Ok(())
    }

    /// 启动 2FA 绑定流程（禁止覆盖已激活的 2FA 配置，彻底修复自锁定漏洞）
    pub async fn initiate_totp(
        db: &DatabaseConnection,
        user_id: Uuid,
        password: &str,
    ) -> crate::errors::AppResult<crate::dtos::auth::TwoFactorEnableResource> {
        use crate::errors::AppError;
        use totp_rs::{Algorithm, Builder as TotpBuilder, Secret};

        Self::verify_user_password(db, user_id, password).await?;

        let user = super::user::Entity::find_by_id(db, user_id)
            .await?
            .ok_or_else(|| AppError::not_found("User not found"))?;
        if user.two_factor_enabled {
            return Err(AppError::conflict(
                "Two-factor authentication is already enabled; disable it before re-enrolling",
            ));
        }

        let secret = Secret::generate();
        let secret_base32 = secret.to_base32();
        let backup_codes = Self::generate_backup_codes(10);

        let totp = TotpBuilder::new()
            .with_algorithm(Algorithm::SHA1)
            .with_digits(6)
            .with_skew(1)
            .with_step_duration(30)
            .with_secret(secret)
            .with_account_name(user.email.as_str())
            .with_issuer(Some(crate::common::consts::app::APP_NAME))
            .build()
            .map_err(|e| AppError::internal(format!("Failed to build TOTP: {e}")))?;

        let totp_uri = totp
            .to_url()
            .map_err(|e| AppError::internal(format!("Failed to get TOTP URL: {e}")))?;

        let Some(_) = Self::upsert_pending_if_unverified(db, user_id, &secret_base32, &backup_codes).await? else {
            return Err(AppError::conflict(
                "Two-factor authentication is already active; disable it first",
            ));
        };

        Ok(crate::dtos::auth::TwoFactorEnableResource { totp_uri, backup_codes })
    }

    /// 校验 TOTP 动态码（支持已登录首次绑定激活，或未登录 Challenge 单事务登录验证 + 缓存防重放）
    pub async fn verify_totp_for_login_or_bind(
        ctx: &loco_rs::app::AppContext,
        authed_user_id: Option<Uuid>,
        challenge_token: Option<&str>,
        code: &str,
        ip: Option<String>,
        user_agent: Option<String>,
    ) -> crate::errors::AppResult<crate::dtos::auth::TwoFactorVerifyResponse> {
        use crate::{
            dtos::auth::{SessionResource, TwoFactorVerifyResponse, UserResource},
            errors::AppError,
        };

        let code_owned = code.trim().to_string();
        let challenge_owned = challenge_token.map(str::to_string);
        let db = &ctx.db;

        // 1. 已登录绑定激活分支
        if let Some(uid) = authed_user_id {
            let (updated_user, matched_step) = db
                .transaction_async(async move |txn| {
                    let tf = Self::find_by_user_id_for_update(txn, uid)
                        .await?
                        .ok_or_else(|| AppError::bad_request("2FA not configured for user"))?;
                    if tf.is_locked() {
                        return Err(AppError::forbidden(
                            "2FA verification is locked due to too many failed attempts",
                        ));
                    }
                    let Some(step) = tf.check_totp_step(&code_owned) else {
                        tf.record_failed_attempt(txn).await?;
                        return Err(AppError::bad_request("Invalid TOTP code"));
                    };
                    Self::confirm_enabled(txn, uid).await?;
                    let user = super::user::Entity::find_by_id(txn, uid)
                        .await?
                        .ok_or_else(|| AppError::not_found("User not found"))?;
                    let user = user.set_two_factor_enabled(txn, true).await?;
                    Ok::<_, AppError>((user, step))
                })
                .await
                .map_err(AppError::from)?;

            let replay_key = format!("totp-used:{uid}:{matched_step}");
            let _ = ctx
                .cache
                .insert_with_expiry(&replay_key, &true, std::time::Duration::from_secs(90))
                .await;

            return Ok(TwoFactorVerifyResponse {
                token: None,
                user: UserResource::from(updated_user),
                session: None,
            });
        }

        // 2. 登录 Challenge 验证分支（先做防重放预检，再进入单事务锁行 + 消费 challenge + 签发会话）
        let Some(raw_ch) = challenge_owned else {
            return Err(AppError::unauthorized("Authentication or challenge token required"));
        };
        let identifier = format!(
            "two-factor-challenge:{}",
            super::verification::Entity::hash_value(&raw_ch)
        );

        let pre_record = super::verification::Entity::find_valid_by_identifier(db, &identifier)
            .await?
            .ok_or_else(|| AppError::unauthorized("Invalid or expired 2FA challenge token"))?;
        let pre_uid = AppError::parse_uuid(&pre_record.value, "userId")?;
        let pre_tf = Self::find_by_user_id(db, pre_uid)
            .await?
            .ok_or_else(|| AppError::bad_request("2FA not configured for user"))?;
        if let Some(pre_step) = pre_tf.check_totp_step(&code_owned) {
            let replay_key = format!("totp-used:{pre_uid}:{pre_step}");
            if ctx.cache.get::<bool>(&replay_key).await.ok().flatten() == Some(true) {
                return Err(AppError::bad_request("TOTP code already used, wait for the next code"));
            }
        }

        let (resp, uid, matched_step) = db
            .transaction_async(async move |txn| {
                let record = super::verification::Entity::find_valid_by_identifier(txn, &identifier)
                    .await?
                    .ok_or_else(|| AppError::unauthorized("Invalid or expired 2FA challenge token"))?;
                let uid = AppError::parse_uuid(&record.value, "userId")?;

                let tf = Self::find_by_user_id_for_update(txn, uid)
                    .await?
                    .ok_or_else(|| AppError::bad_request("2FA not configured for user"))?;
                if tf.is_locked() {
                    return Err(AppError::forbidden(
                        "2FA verification is locked due to too many failed attempts",
                    ));
                }
                if !tf.verified {
                    return Err(AppError::bad_request("2FA not verified for user"));
                }

                let user = super::user::Entity::find_by_id_with_deleted(txn, uid)
                    .await?
                    .ok_or_else(|| AppError::not_found("User not found"))?;
                if user.is_deleted() {
                    return Err(AppError::forbidden("Account has been deleted"));
                }
                if user.is_banned() {
                    return Err(AppError::account_banned("Account is banned"));
                }

                let Some(step) = tf.check_totp_step(&code_owned) else {
                    tf.record_failed_attempt(txn).await?;
                    return Err(AppError::bad_request("Invalid TOTP code"));
                };

                if !record.consume(txn).await? {
                    return Err(AppError::unauthorized("Invalid or expired 2FA challenge token"));
                }
                tf.reset_failed_attempts(txn).await?;

                let (session, raw_token) = super::session::Entity::create_session(txn, user.id, ip, user_agent).await?;
                let user = user.update_last_login(txn, "two-factor-totp").await?;

                Ok::<_, AppError>((
                    TwoFactorVerifyResponse {
                        token: Some(raw_token),
                        user: UserResource::from(user),
                        session: Some(SessionResource::from(session)),
                    },
                    uid,
                    step,
                ))
            })
            .await
            .map_err(AppError::from)?;

        // TOTP 90s 窗口登记已使用时间步，防止跨 challenge 重放
        let replay_key = format!("totp-used:{uid}:{matched_step}");
        let _ = ctx
            .cache
            .insert_with_expiry(&replay_key, &true, std::time::Duration::from_secs(90))
            .await;

        Ok(resp)
    }

    /// 校验并消费备用恢复码（**单一事务**：先校验/消费 Challenge 与用户状态，再扣减恢复码，杜绝误烧毁）
    pub async fn verify_backup_code_for_login(
        db: &DatabaseConnection,
        authed_user_id: Option<Uuid>,
        challenge_token: Option<&str>,
        code: &str,
        ip: Option<String>,
        user_agent: Option<String>,
    ) -> crate::errors::AppResult<crate::dtos::auth::TwoFactorVerifyResponse> {
        use crate::{
            dtos::auth::{SessionResource, TwoFactorVerifyResponse, UserResource},
            errors::AppError,
        };

        let code_owned = code.trim().to_string();
        let challenge_owned = challenge_token.map(str::to_string);

        db.transaction_async(async move |txn| {
            let (uid, challenge_record) = if let Some(uid) = authed_user_id {
                (uid, None)
            } else if let Some(raw_ch) = challenge_owned {
                let identifier = format!(
                    "two-factor-challenge:{}",
                    super::verification::Entity::hash_value(&raw_ch)
                );
                let record = super::verification::Entity::find_valid_by_identifier(txn, &identifier)
                    .await?
                    .ok_or_else(|| AppError::unauthorized("Invalid or expired 2FA challenge token"))?;
                let uid = AppError::parse_uuid(&record.value, "userId")?;
                (uid, Some(record))
            } else {
                return Err(AppError::unauthorized("Authentication or challenge token required"));
            };

            let user = super::user::Entity::find_by_id_with_deleted(txn, uid)
                .await?
                .ok_or_else(|| AppError::not_found("User not found"))?;
            if user.is_deleted() {
                return Err(AppError::forbidden("Account has been deleted"));
            }
            if user.is_banned() {
                return Err(AppError::account_banned("Account is banned"));
            }

            let tf = Self::find_by_user_id_for_update(txn, uid)
                .await?
                .ok_or_else(|| AppError::bad_request("2FA not configured for user"))?;
            if tf.is_locked() {
                return Err(AppError::forbidden(
                    "2FA verification is locked due to too many failed attempts",
                ));
            }
            if !tf.verified {
                return Err(AppError::bad_request("2FA not configured for user"));
            }

            if let Some(record) = challenge_record
                && !record.consume(txn).await?
            {
                return Err(AppError::unauthorized("Invalid or expired 2FA challenge token"));
            }

            if !tf.consume_backup_code_in_tx(txn, &code_owned).await? {
                tf.record_failed_attempt(txn).await?;
                return Err(AppError::bad_request("Invalid backup code"));
            }

            let (session, raw_token) = super::session::Entity::create_session(txn, user.id, ip, user_agent).await?;
            let user = user.update_last_login(txn, "two-factor-backup").await?;

            Ok(TwoFactorVerifyResponse {
                token: Some(raw_token),
                user: UserResource::from(user),
                session: Some(SessionResource::from(session)),
            })
        })
        .await
        .map_err(AppError::from)
    }

    /// 校验密码并禁用 2FA（原子事务）
    pub async fn disable_for_user_with_password(
        db: &DatabaseConnection,
        user_id: Uuid,
        password: &str,
    ) -> crate::errors::AppResult<()> {
        use crate::errors::AppError;

        Self::verify_user_password(db, user_id, password).await?;
        db.transaction_async(async move |txn| {
            Self::disable_for_user(txn, user_id).await?;
            let user = super::user::Entity::find_by_id(txn, user_id)
                .await?
                .ok_or_else(|| AppError::not_found("User not found"))?;
            user.set_two_factor_enabled(txn, false).await?;
            Ok::<_, AppError>(())
        })
        .await
        .map_err(AppError::from)
    }

    /// 校验密码并重新生成 10 组备用恢复码
    pub async fn regenerate_backup_codes_with_password(
        db: &DatabaseConnection,
        user_id: Uuid,
        password: &str,
    ) -> crate::errors::AppResult<crate::dtos::auth::TwoFactorBackupCodesResource> {
        Self::verify_user_password(db, user_id, password).await?;
        let new_codes = Self::generate_backup_codes(10);
        Self::update_backup_codes(db, user_id, &new_codes)
            .await
            .map_err(|e| match e {
                ModelError::EntityNotFound => crate::errors::AppError::bad_request("2FA is not configured"),
                other => crate::errors::AppError::from(other),
            })?;
        Ok(crate::dtos::auth::TwoFactorBackupCodesResource {
            backup_codes: new_codes,
        })
    }
}
