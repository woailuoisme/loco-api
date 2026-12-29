use axum::http::HeaderMap;
use loco_rs::prelude::*;

use crate::{
    common::consts::openapi::TAG_SIGNIN,
    dtos::{auth::*, common::ValidJson},
    errors::AppResult,
    services::auth::otp,
};

use super::cookie::*;

/// 发送邮箱验证码 OTP
#[utoipa::path(
    post,
    path = "/v1/auth/email-otp/send-verification-otp",
    summary = "发送邮箱验证码",
    description = "发送 6 位邮箱验证码",
    request_body = SendEmailOtpRequest,
    responses(
        (status = 200, description = "验证码发送成功", body = StatusResource)
    ),
    tag = TAG_SIGNIN
)]
#[debug_handler]
pub async fn send_verification_otp(
    State(ctx): State<AppContext>,
    ValidJson(params): ValidJson<SendEmailOtpRequest>,
) -> AppResult<Json<StatusResource>> {
    Ok(Json(otp::send_email_otp(&ctx, &params).await?))
}

/// 检查邮箱 OTP 验证码
#[utoipa::path(
    post,
    path = "/v1/auth/email-otp/check-verification-otp",
    summary = "校验邮箱验证码",
    description = "预校验邮箱验证码",
    request_body = CheckEmailOtpRequest,
    responses(
        (status = 200, description = "验证码有效", body = StatusResource)
    ),
    tag = TAG_SIGNIN
)]
#[debug_handler]
pub async fn check_verification_otp(
    State(ctx): State<AppContext>,
    ValidJson(params): ValidJson<CheckEmailOtpRequest>,
) -> AppResult<Json<StatusResource>> {
    Ok(Json(otp::check_email_otp(&ctx.db, &params).await?))
}

/// 邮箱 OTP 验证码登录
#[utoipa::path(
    post,
    path = "/v1/auth/sign-in/email-otp",
    summary = "邮箱验证码登录",
    description = "使用邮箱验证码登录（开启 2FA 时返回 Challenge）",
    request_body = SignInEmailOtpRequest,
    responses(
        (status = 200, description = "登录成功或需要两步验证", body = SignInResponse)
    ),
    tag = TAG_SIGNIN
)]
#[debug_handler]
pub async fn sign_in_email_otp(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    ValidJson(params): ValidJson<SignInEmailOtpRequest>,
) -> AppResult<Response> {
    let (ip, ua) = extract_client_info(&ctx, &headers);
    let res = otp::sign_in_email_otp(&ctx.db, &params, ip, ua).await?;
    Ok(format_sign_in_result(&ctx, res, None))
}

/// 验证邮箱
#[utoipa::path(
    post,
    path = "/v1/auth/email-otp/verify-email",
    summary = "验证邮箱",
    description = "使用邮箱验证码完成邮箱验证",
    request_body = VerifyEmailOtpRequest,
    responses(
        (status = 200, description = "邮箱验证成功", body = VerifyEmailOtpResource)
    ),
    tag = TAG_SIGNIN
)]
#[debug_handler]
pub async fn verify_email(
    State(ctx): State<AppContext>,
    ValidJson(params): ValidJson<VerifyEmailOtpRequest>,
) -> AppResult<Json<VerifyEmailOtpResource>> {
    Ok(Json(otp::verify_email_otp(&ctx.db, &params).await?))
}

/// 邮箱验证码重置密码
#[utoipa::path(
    post,
    path = "/v1/auth/email-otp/reset-password",
    summary = "邮箱验证码重置密码",
    description = "使用邮箱验证码重置密码",
    request_body = ResetPasswordEmailOtpRequest,
    responses(
        (status = 200, description = "密码重置成功", body = StatusResource)
    ),
    tag = TAG_SIGNIN
)]
#[debug_handler]
pub async fn reset_password(
    State(ctx): State<AppContext>,
    ValidJson(params): ValidJson<ResetPasswordEmailOtpRequest>,
) -> AppResult<Json<StatusResource>> {
    Ok(Json(otp::reset_password_email_otp(&ctx.db, &params).await?))
}
