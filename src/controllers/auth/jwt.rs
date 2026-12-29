use loco_rs::prelude::*;

use crate::{
    common::consts::openapi::TAG_SESSION, controllers::extractors::AuthSession, dtos::auth::*, errors::AppResult,
    services::auth::jwt,
};

/// 获取用户 JWT 令牌
#[utoipa::path(
    get,
    path = "/v1/auth/token",
    summary = "签发 JWT 令牌",
    description = "签发短期 JWT 令牌",
    responses(
        (status = 200, description = "签发成功", body = JwtTokenResource)
    ),
    security(
        ("bearer_auth" = [])
    ),
    tag = TAG_SESSION
)]
#[debug_handler]
pub async fn get_jwt_token(State(ctx): State<AppContext>, auth: AuthSession) -> AppResult<Json<JwtTokenResource>> {
    Ok(Json(jwt::issue_jwt_token(&ctx, &auth.user)?))
}

/// 获取公开 JWKS 密钥集
#[utoipa::path(
    get,
    path = "/v1/auth/jwks",
    summary = "JWKS 公钥集",
    description = "返回 JWKS 公钥集",
    responses(
        (status = 200, description = "获取成功", body = JwksResource)
    ),
    tag = TAG_SESSION
)]
#[debug_handler]
pub async fn get_jwks() -> AppResult<Json<JwksResource>> {
    Ok(Json(jwt::get_jwks()))
}
