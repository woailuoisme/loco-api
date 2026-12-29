//! # 邮箱 OTP 外部发信编排与核验模块
//!
//! 安全加固：
//! - DB 仅存 OTP 的 SHA-256 哈希；
//! - 通过 `NotificationWorker::enqueue_auth_otp` 异步发信，杜绝请求线程阻塞与发信失败导致的 60s 锁死；
//! - 同邮箱跨类型冷却限频，防 3 倍邮件轰炸；
//! - `pg_advisory_xact_lock` 事务锁串行化校验/失败计数，杜绝并发爆破；
//! - `sign_in_email_otp` 拦截 `is_deleted()` 并统一经过 `Session::issue_sign_in_outcome`（强制 2FA）。

use chrono::{Duration, Utc};
use loco_rs::prelude::*;
use secrecy::ExposeSecret;

use crate::{
    common::{consts, utils::code::CodeUtil},
    dtos::auth::{
        CheckEmailOtpRequest, EmailOtpType, ResetPasswordEmailOtpRequest, SendEmailOtpRequest, SignInEmailOtpRequest,
        SignInResponse, StatusResource, UserResource, VerifyEmailOtpRequest, VerifyEmailOtpResource,
    },
    errors::{AppError, AppResult},
    models::{account, session, user, verification},
    workers::notification::NotificationWorker,
};

fn otp_identifier(otp_type: EmailOtpType, email: &str) -> String {
    format!("email-otp:{otp_type}:{email}")
}

fn otp_global_cooldown_id(email: &str) -> String {
    format!("email-otp-cooldown:{email}")
}

/// 在事务 + 咨询锁内原子校验（或消费）OTP 哈希并更新失败锁定状态
async fn verify_or_consume_otp(
    db: &DatabaseConnection,
    identifier: &str,
    raw_code: &str,
    consume: bool,
) -> AppResult<()> {
    let id_owned = identifier.to_string();
    let code_owned = raw_code.to_string();

    db.transaction_async(async move |txn| {
        verification::Entity::lock_identifier(txn, &id_owned).await?;

        if verification::Entity::otp_is_locked(txn, &id_owned).await? {
            return Err(AppError::rate_limited("Too many failed attempts, please retry later"));
        }

        let ok = if consume {
            verification::Entity::consume_hashed(txn, &id_owned, &code_owned).await?
        } else {
            verification::Entity::peek_valid_hashed(txn, &id_owned, &code_owned).await?
        };

        if !ok {
            let locked = verification::Entity::record_otp_failure(txn, &id_owned).await?;
            return if locked {
                Err(AppError::rate_limited("Too many failed attempts, please retry later"))
            } else {
                Err(AppError::otp_invalid("Invalid or expired OTP"))
            };
        }

        verification::Entity::clear_otp_failures(txn, &id_owned).await?;
        Ok::<_, AppError>(())
    })
    .await
    .map_err(AppError::from)
}

/// 发送邮箱验证码 OTP（哈希落库 + 异步 Worker 投递 + 防邮箱枚举）
pub async fn send_email_otp(ctx: &AppContext, params: &SendEmailOtpRequest) -> AppResult<StatusResource> {
    let email = params.email.trim().to_lowercase();
    let identifier = otp_identifier(params.otp_type, &email);
    let global_cooldown = otp_global_cooldown_id(&email);

    let mailer_enabled = ctx
        .config
        .mailer
        .as_ref()
        .is_some_and(|m| m.stub || m.smtp.as_ref().is_some_and(|s| s.enable));
    if !mailer_enabled {
        return Err(AppError::service_unavailable(
            "Email delivery service is not configured",
        ));
    }

    let otp = CodeUtil::generate_otp();
    let otp_for_db = otp.clone();
    let email_for_tx = email.clone();
    let id_for_tx = identifier.clone();
    let cooldown_for_tx = global_cooldown.clone();

    ctx.db
        .transaction_async(async move |txn| {
            verification::Entity::lock_identifier(txn, &cooldown_for_tx).await?;
            if verification::Entity::otp_is_locked(txn, &id_for_tx).await? {
                return Err(AppError::rate_limited("Too many failed attempts, please retry later"));
            }
            if let Some(existing) = verification::Entity::find_valid_by_identifier(txn, &cooldown_for_tx).await? {
                let until = existing.created_at + Duration::seconds(consts::auth::OTP_RESEND_COOLDOWN_SECS);
                if until > Utc::now() {
                    return Err(AppError::rate_limited(
                        "OTP sent too recently, please wait before requesting again",
                    ));
                }
            }
            verification::Entity::create_record(txn, &cooldown_for_tx, "1", consts::auth::OTP_RESEND_COOLDOWN_SECS)
                .await?;
            verification::Entity::create_hashed_record(txn, &id_for_tx, &otp_for_db, consts::auth::OTP_TTL_SECS)
                .await?;
            Ok::<_, AppError>(email_for_tx)
        })
        .await
        .map_err(AppError::from)?;

    // 防邮箱枚举：无论账号是否存在均统一走异步入列逻辑（非登录场景仅存在用户时真实投递）
    let existing_user = user::Entity::find_by_email(&ctx.db, &email).await?;
    let target_name = match (params.otp_type, existing_user) {
        (_, Some(u)) => Some(u.name),
        (EmailOtpType::SignIn, None) => Some(email.clone()),
        _ => None,
    };

    if let Some(name) = target_name
        && let Err(err) = NotificationWorker::enqueue_auth_otp(ctx, email.clone(), name, otp).await
    {
        // 入列失败时尽力清理 OTP 与冷却锁，允许用户立刻重试
        let _ = verification::Entity::delete_by_identifier(&ctx.db, &identifier).await;
        let _ = verification::Entity::delete_by_identifier(&ctx.db, &global_cooldown).await;
        tracing::error!(error = %err, email = %email, "投递 OTP 异步邮件任务失败");
        return Err(AppError::internal("Failed to enqueue verification email"));
    }

    tracing::info!(email = %email, otp_type = %params.otp_type, "Email OTP generated and queued");
    Ok(StatusResource::ok())
}

/// 检查邮箱 OTP 有效性（不消耗）
pub async fn check_email_otp(db: &DatabaseConnection, params: &CheckEmailOtpRequest) -> AppResult<StatusResource> {
    let email = params.email.trim().to_lowercase();
    let identifier = otp_identifier(params.otp_type, &email);
    verify_or_consume_otp(db, &identifier, &params.otp, false).await?;
    Ok(StatusResource::ok())
}

/// 邮箱 OTP 登录（拦截软删/封禁并统一经过 2FA 闸门）
pub async fn sign_in_email_otp(
    db: &DatabaseConnection,
    params: &SignInEmailOtpRequest,
    ip: Option<String>,
    user_agent: Option<String>,
) -> AppResult<(SignInResponse, Option<String>)> {
    let email = params.email.trim().to_lowercase();
    let identifier = otp_identifier(EmailOtpType::SignIn, &email);
    verify_or_consume_otp(db, &identifier, &params.otp, true).await?;

    let display_name = params.name.clone();
    let image = params.image.clone();

    db.transaction_async(async move |txn| {
        let user = match user::Entity::find_by_email(txn, &email).await? {
            Some(u) => {
                if u.is_deleted() {
                    return Err(AppError::forbidden("Account has been deleted"));
                }
                if u.is_banned() {
                    return Err(AppError::account_banned("Account is banned"));
                }
                if !u.email_verified {
                    u.set_email_verified(txn, true).await?
                } else {
                    u
                }
            }
            None => {
                let name = display_name.as_deref().unwrap_or(&email);
                let new_user = user::Entity::create_user(txn, &email, name, None, image)
                    .await
                    .map_err(|e| {
                        if AppError::is_model_unique_violation(&e) {
                            AppError::email_exists("An account with this email already exists")
                        } else {
                            AppError::from(e)
                        }
                    })?;
                new_user.set_email_verified(txn, true).await?
            }
        };

        session::Entity::issue_sign_in_outcome(txn, user, "email-otp", ip, user_agent).await
    })
    .await
    .map_err(AppError::from)
}

/// 验证邮箱 OTP
pub async fn verify_email_otp(
    db: &DatabaseConnection,
    params: &VerifyEmailOtpRequest,
) -> AppResult<VerifyEmailOtpResource> {
    let email = params.email.trim().to_lowercase();
    let identifier = otp_identifier(EmailOtpType::EmailVerification, &email);
    verify_or_consume_otp(db, &identifier, &params.otp, true).await?;

    let user = user::Entity::find_by_email(db, &email)
        .await?
        .ok_or_else(|| AppError::not_found("User not found"))?;
    let updated_user = user.set_email_verified(db, true).await?;
    Ok(VerifyEmailOtpResource {
        status: true,
        user: UserResource::from(updated_user),
    })
}

/// 使用邮箱 OTP 重置密码并吊销全部活跃会话
pub async fn reset_password_email_otp(
    db: &DatabaseConnection,
    params: &ResetPasswordEmailOtpRequest,
) -> AppResult<StatusResource> {
    let email = params.email.trim().to_lowercase();
    let identifier = otp_identifier(EmailOtpType::ForgetPassword, &email);
    verify_or_consume_otp(db, &identifier, &params.otp, true).await?;

    let new_password = params.password.expose_secret().to_string();
    db.transaction_async(async move |txn| {
        let user = user::Entity::find_by_email(txn, &email)
            .await?
            .ok_or_else(|| AppError::not_found("User not found"))?;

        if let Some(credential) = account::Entity::find_credential_by_user(txn, user.id).await? {
            credential.update_password(txn, &new_password).await?;
        } else {
            account::Entity::create_credential(txn, user.id, &user.email, &new_password).await?;
        }
        session::Entity::revoke_all_sessions(txn, user.id).await?;
        Ok::<_, AppError>(())
    })
    .await
    .map_err(AppError::from)?;

    Ok(StatusResource::ok())
}
