//! JWT 签发与 JWKS 元数据模块（HS256，校验 ≥32 字节密钥）

use chrono::Utc;
use loco_rs::app::AppContext;

use crate::{
    dtos::auth::{JwksResource, JwtTokenResource},
    errors::{AppError, AppResult},
    models::user,
};

const JWT_ISSUER: &str = "loco-auth";
const JWT_AUDIENCE: &str = "loco-client";

/// 为已认证且未被封禁/软删的用户签发短期 HS256 JWT 令牌
pub fn issue_jwt_token(ctx: &AppContext, user: &user::Model) -> AppResult<JwtTokenResource> {
    if user.is_deleted() {
        return Err(AppError::forbidden("Account has been deleted"));
    }
    if user.is_banned() {
        return Err(AppError::account_banned("Account is banned"));
    }

    let jwt_config = ctx.config.get_jwt_config().map_err(|e| {
        tracing::error!(error = %e, "JWT configuration missing or invalid");
        AppError::internal("JWT signing secret is not configured")
    })?;
    let secret = jwt_config.secret.trim();
    if secret.len() < 32 {
        tracing::error!(len = secret.len(), "JWT signing secret shorter than 32 bytes");
        return Err(AppError::internal("JWT signing secret is misconfigured"));
    }

    #[derive(serde::Serialize)]
    struct Claims<'a> {
        sub: &'a str,
        email: &'a str,
        name: &'a str,
        role: &'a str,
        exp: usize,
        iat: usize,
        iss: &'a str,
        aud: &'a str,
    }

    let now = usize::try_from(Utc::now().timestamp())
        .map_err(|_| AppError::internal("System clock returned negative timestamp"))?;
    let ttl = usize::try_from(jwt_config.expiration).map_err(|_| AppError::internal("JWT expiration out of range"))?;
    let exp = now
        .checked_add(ttl)
        .ok_or_else(|| AppError::internal("JWT expiration timestamp overflow"))?;
    let sub = user.id.to_string();
    let claims = Claims {
        sub: &sub,
        email: &user.email,
        name: &user.name,
        role: &user.role,
        exp,
        iat: now,
        iss: JWT_ISSUER,
        aud: JWT_AUDIENCE,
    };

    let header = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256);
    let key = jsonwebtoken::EncodingKey::from_secret(secret.as_bytes()).map_err(|e| {
        tracing::error!(error = %e, "JWT secret invalid");
        AppError::internal("Internal token signing error")
    })?;
    let token = jsonwebtoken::encode(&header, &claims, &key).map_err(|e| {
        tracing::error!(error = %e, "JWT encoding failed");
        AppError::internal("Internal token signing error")
    })?;

    Ok(JwtTokenResource { token })
}

/// 返回公开 JWKS（HS256 对称密钥绝不对外暴露；返回空 `keys` 避免输出违反 RFC 7517 §6.4 的残缺 `oct` JWK）
#[must_use]
pub fn get_jwks() -> JwksResource {
    JwksResource { keys: Vec::new() }
}
