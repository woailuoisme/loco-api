//! # 控制器认证与权限提取器 (AuthSession & AdminUser)
//!
//! 归属控制器层，避免 DTO 层反向依赖控制器或 ORM 模型。

use axum::{
    extract::{FromRef, FromRequestParts},
    http::{HeaderMap, Method, request::Parts},
};
use loco_rs::app::AppContext;

use crate::{
    controllers::auth::cookie::{
        SESSION_COOKIE_SUFFIX, extract_cookie_value, extract_token_from_headers, is_secure_cookie_env,
        verify_cookie_csrf,
    },
    errors::AppError,
    models::{session, user},
};

/// 认证会话提取器（双轨提取 Bearer Token / `__Host-` Cookie 并校验 CSRF）
#[derive(Debug, Clone)]
pub struct AuthSession {
    pub token: String,
    pub session: session::Model,
    pub user: user::Model,
}

impl<S> FromRequestParts<S> for AuthSession
where
    S: Send + Sync,
    AppContext: FromRef<S>,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let ctx = AppContext::from_ref(state);
        let is_prod = is_secure_cookie_env(&ctx);
        if matches!(
            parts.method,
            Method::POST | Method::PUT | Method::PATCH | Method::DELETE
        ) && extract_cookie_value(&parts.headers, is_prod, SESSION_COOKIE_SUFFIX).is_some()
        {
            verify_cookie_csrf(&ctx, &parts.headers)?;
        }

        let Some(token) = extract_token_from_headers(&parts.headers, is_prod) else {
            return Err(AppError::unauthorized("Unauthorized: missing session token"));
        };

        let session = session::Entity::find_valid_by_token(&ctx.db, &token)
            .await
            .map_err(|e| {
                tracing::error!(error = %e, "认证域会话查询失败");
                AppError::internal("Internal authentication error")
            })?
            .ok_or_else(|| AppError::unauthorized("Session expired or invalid"))?;

        let user = user::Entity::find_by_id_with_deleted(&ctx.db, session.user_id)
            .await
            .map_err(|e| {
                tracing::error!(error = %e, "认证域用户查询失败");
                AppError::internal("Internal authentication error")
            })?
            .ok_or_else(|| AppError::unauthorized("User not found"))?;

        if user.is_deleted() {
            return Err(AppError::forbidden("Account has been deleted"));
        }
        if user.is_banned() {
            return Err(AppError::account_banned("Account is banned"));
        }

        let session = session.touch_sliding_window(&ctx.db).await.map_err(|e| {
            tracing::error!(error = %e, "会话滑动续期失败");
            AppError::internal("Internal authentication error")
        })?;

        Ok(Self { token, session, user })
    }
}

/// 管理员会话提取器（基于 `AuthSession` 强制校验 `user.is_admin()`，同时保留 `session`/`token`）
#[derive(Debug, Clone)]
pub struct AdminUser(pub user::Model, pub session::Model, pub String);

impl<S> FromRequestParts<S> for AdminUser
where
    S: Send + Sync,
    AppContext: FromRef<S>,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let auth = AuthSession::from_request_parts(parts, state).await?;
        if !auth.user.is_admin() {
            return Err(AppError::forbidden("Access denied: admin role required"));
        }
        Ok(Self(auth.user, auth.session, auth.token))
    }
}

/// 可选认证探测：有有效活跃会话时返回 `user_id`，否则返回 `None`
pub async fn extract_optional_auth(ctx: &AppContext, headers: &HeaderMap) -> Option<uuid::Uuid> {
    let token = extract_token_from_headers(headers, is_secure_cookie_env(ctx))?;
    let session = session::Entity::find_valid_by_token(&ctx.db, &token)
        .await
        .ok()
        .flatten()?;
    let user = user::Entity::find_by_id(&ctx.db, session.user_id)
        .await
        .ok()
        .flatten()?;
    user.is_active().then_some(session.user_id)
}
