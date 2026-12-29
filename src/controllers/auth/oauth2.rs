use axum::http::HeaderMap;
use loco_rs::prelude::*;

use crate::{
    common::consts::openapi::TAG_SIGNIN,
    dtos::{
        auth::*,
        common::{ValidJson, ValidQuery},
    },
    errors::AppResult,
    services::auth::oauth2,
};

use super::cookie::*;

/// 通用 OAuth2 登录重定向地址获取
#[utoipa::path(
    post,
    path = "/v1/auth/sign-in/oauth2",
    summary = "OAuth2 跳转",
    description = "生成 OAuth2 跳转地址",
    request_body = SignInOAuth2Request,
    responses(
        (status = 200, description = "生成成功", body = OAuth2UrlResource)
    ),
    tag = TAG_SIGNIN
)]
#[debug_handler]
pub async fn sign_in_oauth2(
    State(ctx): State<AppContext>,
    ValidJson(params): ValidJson<SignInOAuth2Request>,
) -> AppResult<Response> {
    let (res, state) = oauth2::sign_in_oauth2(&ctx, &params).await?;
    Ok(respond_with_oauth_state_cookie(&ctx, &state, res))
}

/// OAuth2 回调登录凭证校验
#[utoipa::path(
    get,
    path = "/v1/auth/oauth2/callback",
    summary = "OAuth2 回调",
    description = "处理 OAuth2 回调（开启 2FA 时返回 Challenge）",
    params(
        ("code" = Option<String>, Query, description = "OAuth2 授权码"),
        ("state" = Option<String>, Query, description = "OAuth2 状态校验值"),
        ("error" = Option<String>, Query, description = "OAuth2 错误码")
    ),
    responses(
        (status = 200, description = "登录成功或需要两步验证", body = SignInResponse)
    ),
    tag = TAG_SIGNIN
)]
#[debug_handler]
pub async fn oauth2_callback(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    ValidQuery(params): ValidQuery<OAuth2CallbackRequest>,
) -> AppResult<Response> {
    let (ip, ua) = extract_client_info(&ctx, &headers);
    let expected_state = extract_oauth_state_cookie(&headers, is_secure_cookie_env(&ctx));
    let res = oauth2::oauth2_callback(&ctx, &params, expected_state.as_deref(), ip, ua).await?;
    Ok(format_sign_in_result(&ctx, res, Some(OAUTH_STATE_COOKIE_SUFFIX)))
}

/// Google One Tap 凭证回调登录
#[utoipa::path(
    post,
    path = "/v1/auth/one-tap/callback",
    summary = "Google 登录",
    description = "校验 One Tap 凭据（开启 2FA 时返回 Challenge）",
    request_body = OneTapCallbackRequest,
    responses(
        (status = 200, description = "登录成功或需要两步验证", body = SignInResponse)
    ),
    tag = TAG_SIGNIN
)]
#[debug_handler]
pub async fn one_tap_callback(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    ValidJson(params): ValidJson<OneTapCallbackRequest>,
) -> AppResult<Response> {
    let (ip, ua) = extract_client_info(&ctx, &headers);
    let res = oauth2::one_tap_callback(&ctx, &params, ip, ua).await?;
    Ok(format_sign_in_result(&ctx, res, None))
}
