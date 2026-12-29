// auth mailer
use loco_rs::prelude::*;
use serde_json::json;

use crate::{
    common::consts::{app::APP_NAME, auth::OTP_EXPIRATION_MIN, auth::VERIFICATION_TTL_SECS},
    models::user,
};

static WELCOME: Dir<'_> = include_dir!("src/mailers/auth/welcome");
static FORGOT: Dir<'_> = include_dir!("src/mailers/auth/forgot");
static OTP: Dir<'_> = include_dir!("src/mailers/auth/otp");

#[expect(
    clippy::module_name_repetitions,
    reason = "Mailer 实体名需带域前缀，与模块名 auth 的重复是 Loco 约定"
)]
pub struct AuthMailer {}
impl Mailer for AuthMailer {}
impl AuthMailer {
    /// Sending welcome email the the given user
    ///
    /// # Errors
    ///
    /// When email sending is failed
    pub async fn send_welcome(ctx: &AppContext, user: &user::Model, verify_token: Option<&str>) -> Result<()> {
        Self::mail_template(
            ctx,
            &WELCOME,
            mailer::Args {
                to: user.email.clone(),
                locals: json!({
                  "app_name": APP_NAME,
                  "name": user.name,
                  "verifyToken": verify_token.unwrap_or_default(),
                  "ttl_minutes": VERIFICATION_TTL_SECS / 60,
                  "host": ctx.config.server.full_url()
                }),
                ..Default::default()
            },
        )
        .await?;

        Ok(())
    }

    /// Sending forgot password email
    ///
    /// # Errors
    ///
    /// When email sending is failed
    pub async fn forgot_password(ctx: &AppContext, user: &user::Model, reset_token: &str) -> Result<()> {
        Self::mail_template(
            ctx,
            &FORGOT,
            mailer::Args {
                to: user.email.clone(),
                locals: json!({
                  "app_name": APP_NAME,
                  "name": user.name,
                  "resetToken": reset_token,
                  "host": ctx.config.server.full_url()
                }),
                ..Default::default()
            },
        )
        .await?;

        Ok(())
    }

    /// 向指定邮箱与展示名发送 6 位数字 OTP 验证码邮件
    ///
    /// # Errors
    ///
    /// 当邮件渲染或投递失败时返回 `Result`
    pub async fn send_otp_to_email(ctx: &AppContext, email: &str, name: &str, code: &str) -> Result<()> {
        Self::mail_template(
            ctx,
            &OTP,
            mailer::Args {
                to: email.to_string(),
                locals: json!({
                  "app_name": APP_NAME,
                  "name": name,
                  "code": code,
                  "ttl_minutes": OTP_EXPIRATION_MIN,
                  "host": ctx.config.server.full_url()
                }),
                ..Default::default()
            },
        )
        .await?;

        Ok(())
    }

    /// 发送 6 位数字 OTP 登录验证码邮件
    ///
    /// # Errors
    ///
    /// 当邮件渲染或投递失败时返回 `Result`
    pub async fn send_otp(ctx: &AppContext, user: &user::Model, code: &str) -> Result<()> {
        Self::send_otp_to_email(ctx, &user.email, &user.name, code).await
    }
}
