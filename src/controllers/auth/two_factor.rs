use axum::http::{HeaderMap, StatusCode};
use loco_rs::prelude::*;
use secrecy::ExposeSecret;

use crate::{
    common::consts::openapi::TAG_CREDENTIALS,
    controllers::extractors::{AuthSession, extract_optional_auth},
    dtos::{auth::*, common::ValidJson},
    errors::AppResult,
    models::two_factor,
};

use super::cookie::*;

/// 启用两步验证 (生成 TOTP Secret 与 10 组备用码)
#[utoipa::path(
    post,
    path = "/v1/auth/two-factor/enable",
    summary = "开启两步验证",
    description = "开启两步验证（已激活时需先禁用）",
    request_body = TwoFactorPasswordRequest,
    responses(
        (status = 200, description = "生成两步验证凭证成功", body = TwoFactorEnableResource)
    ),
    security(
        ("bearer_auth" = [])
    ),
    tag = TAG_CREDENTIALS
)]
#[debug_handler]
pub async fn two_factor_enable(
    State(ctx): State<AppContext>,
    auth: AuthSession,
    ValidJson(params): ValidJson<TwoFactorPasswordRequest>,
) -> AppResult<Json<TwoFactorEnableResource>> {
    let res = two_factor::Entity::initiate_totp(&ctx.db, auth.user.id, params.password.expose_secret()).await?;
    Ok(Json(res))
}

/// 校验 TOTP 动态码 (支持已登录激活或未登录登录挑战)
#[utoipa::path(
    post,
    path = "/v1/auth/two-factor/verify-totp",
    summary = "校验动态口令",
    description = "校验 TOTP 并激活绑定或签发会话",
    request_body = VerifyTotpRequest,
    responses(
        (status = 200, description = "TOTP 校验成功", body = TwoFactorVerifyResponse)
    ),
    tag = TAG_CREDENTIALS
)]
#[debug_handler]
pub async fn two_factor_verify_totp(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    ValidJson(params): ValidJson<VerifyTotpRequest>,
) -> AppResult<Response> {
    let is_prod = is_secure_cookie_env(&ctx);
    if uses_challenge_cookie(&headers, is_prod) || uses_session_cookie(&headers, is_prod) {
        verify_cookie_csrf(&ctx, &headers)?;
    }

    let (ip, ua) = extract_client_info(&ctx, &headers);
    let authed_user_id = extract_optional_auth(&ctx, &headers).await;
    let challenge_token = extract_challenge_token_from_headers(&headers, is_prod);

    let res = two_factor::Entity::verify_totp_for_login_or_bind(
        &ctx,
        authed_user_id,
        challenge_token.as_deref(),
        &params.code,
        ip,
        ua,
    )
    .await?;

    if let Some(token) = res.token.clone() {
        Ok(respond_with_session_and_clear(
            &ctx,
            StatusCode::OK,
            &token,
            CHALLENGE_COOKIE_SUFFIX,
            res,
        ))
    } else {
        Ok((StatusCode::OK, Json(res)).into_response())
    }
}

/// 校验备用恢复码
#[utoipa::path(
    post,
    path = "/v1/auth/two-factor/verify-backup-code",
    summary = "校验恢复码",
    description = "使用恢复码登录",
    request_body = VerifyBackupCodeRequest,
    responses(
        (status = 200, description = "备用恢复码校验成功并登录", body = TwoFactorVerifyResponse)
    ),
    tag = TAG_CREDENTIALS
)]
#[debug_handler]
pub async fn two_factor_verify_backup_code(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    ValidJson(params): ValidJson<VerifyBackupCodeRequest>,
) -> AppResult<Response> {
    let is_prod = is_secure_cookie_env(&ctx);
    if uses_challenge_cookie(&headers, is_prod) || uses_session_cookie(&headers, is_prod) {
        verify_cookie_csrf(&ctx, &headers)?;
    }

    let (ip, ua) = extract_client_info(&ctx, &headers);
    let authed_user_id = extract_optional_auth(&ctx, &headers).await;
    let challenge_token = extract_challenge_token_from_headers(&headers, is_prod);

    let res = two_factor::Entity::verify_backup_code_for_login(
        &ctx.db,
        authed_user_id,
        challenge_token.as_deref(),
        &params.code,
        ip,
        ua,
    )
    .await?;

    if let Some(token) = res.token.clone() {
        Ok(respond_with_session_and_clear(
            &ctx,
            StatusCode::OK,
            &token,
            CHALLENGE_COOKIE_SUFFIX,
            res,
        ))
    } else {
        Ok((StatusCode::OK, Json(res)).into_response())
    }
}

/// 禁用两步验证
#[utoipa::path(
    post,
    path = "/v1/auth/two-factor/disable",
    summary = "关闭两步验证",
    description = "关闭两步验证",
    request_body = TwoFactorPasswordRequest,
    responses(
        (status = 200, description = "两步验证关闭成功", body = StatusResource)
    ),
    security(
        ("bearer_auth" = [])
    ),
    tag = TAG_CREDENTIALS
)]
#[debug_handler]
pub async fn two_factor_disable(
    State(ctx): State<AppContext>,
    auth: AuthSession,
    ValidJson(params): ValidJson<TwoFactorPasswordRequest>,
) -> AppResult<Json<StatusResource>> {
    two_factor::Entity::disable_for_user_with_password(&ctx.db, auth.user.id, params.password.expose_secret()).await?;
    Ok(Json(StatusResource::ok()))
}

/// 重新生成 10 组备用恢复码
#[utoipa::path(
    post,
    path = "/v1/auth/two-factor/generate-backup-codes",
    summary = "重生成恢复码",
    description = "重生成恢复码",
    request_body = TwoFactorPasswordRequest,
    responses(
        (status = 200, description = "新备用码生成成功", body = TwoFactorBackupCodesResource)
    ),
    security(
        ("bearer_auth" = [])
    ),
    tag = TAG_CREDENTIALS
)]
#[debug_handler]
pub async fn two_factor_generate_backup_codes(
    State(ctx): State<AppContext>,
    auth: AuthSession,
    ValidJson(params): ValidJson<TwoFactorPasswordRequest>,
) -> AppResult<Json<TwoFactorBackupCodesResource>> {
    let res = two_factor::Entity::regenerate_backup_codes_with_password(
        &ctx.db,
        auth.user.id,
        params.password.expose_secret(),
    )
    .await?;
    Ok(Json(res))
}
