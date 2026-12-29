use axum::http::{HeaderMap, StatusCode};
use loco_rs::prelude::*;
use secrecy::ExposeSecret;

use crate::{
    common::consts::openapi::TAG_SESSION,
    dtos::{auth::*, common::ValidJson},
    errors::{AppError, AppResult},
    models::{session, user},
};

use super::cookie::*;
use crate::controllers::extractors::AuthSession;

/// 邮箱密码注册
#[utoipa::path(
    post,
    path = "/v1/auth/sign-up/email",
    summary = "邮箱密码注册",
    description = "注册并签发会话",
    request_body = SignUpEmailRequest,
    responses(
        (status = 201, description = "注册成功并返回认证会话", body = AuthResource)
    ),
    tag = TAG_SESSION
)]
#[debug_handler]
pub async fn sign_up_email(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    ValidJson(params): ValidJson<SignUpEmailRequest>,
) -> AppResult<Response> {
    let (ip, ua) = extract_client_info(&ctx, &headers);
    let (created_user, created_session, raw_token) = user::Entity::register_with_password(
        &ctx.db,
        &params.email,
        &params.name,
        params.password.expose_secret(),
        params.image,
        ip,
        ua,
    )
    .await?;
    let res = AuthResource {
        token: raw_token.clone(),
        user: UserResource::from(created_user),
        session: Some(SessionResource::from(created_session)),
    };
    Ok(respond_with_session_cookie(&ctx, StatusCode::CREATED, &raw_token, res))
}

/// 邮箱密码登录
#[utoipa::path(
    post,
    path = "/v1/auth/sign-in/email",
    summary = "邮箱密码登录",
    description = "邮箱密码登录（开启 2FA 时返回 Challenge）",
    request_body = SignInEmailRequest,
    responses(
        (status = 200, description = "登录成功或需要两步验证", body = SignInResponse)
    ),
    tag = TAG_SESSION
)]
#[debug_handler]
pub async fn sign_in_email(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    ValidJson(params): ValidJson<SignInEmailRequest>,
) -> AppResult<Response> {
    let (ip, ua) = extract_client_info(&ctx, &headers);
    let res =
        session::Entity::sign_in_with_password(&ctx.db, &params.email, params.password.expose_secret(), false, ip, ua)
            .await?;
    Ok(format_sign_in_result(&ctx, res, None))
}

/// 获取当前会话信息
#[utoipa::path(
    get,
    path = "/v1/auth/get-session",
    summary = "获取当前会话",
    description = "获取当前会话与用户",
    responses(
        (status = 200, description = "获取成功", body = SessionContextResource)
    ),
    security(
        ("bearer_auth" = [])
    ),
    tag = TAG_SESSION
)]
#[debug_handler(state = AppContext)]
pub async fn get_session(auth: AuthSession) -> AppResult<Json<SessionContextResource>> {
    Ok(Json(SessionContextResource {
        session: SessionResource::from(auth.session),
        user: UserResource::from(auth.user),
    }))
}

/// 退出登录
#[utoipa::path(
    post,
    path = "/v1/auth/sign-out",
    summary = "退出登录",
    description = "退出并清除会话",
    responses(
        (status = 200, description = "退出成功", body = StatusResource)
    ),
    tag = TAG_SESSION
)]
#[debug_handler]
pub async fn sign_out(State(ctx): State<AppContext>, headers: HeaderMap) -> AppResult<Response> {
    let is_prod = is_secure_cookie_env(&ctx);
    if uses_session_cookie(&headers, is_prod) {
        verify_cookie_csrf(&ctx, &headers)?;
    }
    if let Some(token) = extract_token_from_headers(&headers, is_prod)
        && let Err(err) = session::Entity::revoke_by_token(&ctx.db, &token).await
    {
        tracing::warn!(error = %err, "退出登录时撤销会话失败");
    }

    Ok(respond_clearing_session_cookie(
        &ctx,
        StatusCode::OK,
        StatusResource::ok(),
    ))
}

/// 查询当前用户所有活跃会话
#[utoipa::path(
    get,
    path = "/v1/auth/list-sessions",
    summary = "查询用户所有活跃会话",
    description = "列出所有活跃会话",
    responses(
        (status = 200, description = "获取会话列表成功", body = Vec<SessionResource>)
    ),
    security(
        ("bearer_auth" = [])
    ),
    tag = TAG_SESSION
)]
#[debug_handler]
pub async fn list_sessions(State(ctx): State<AppContext>, auth: AuthSession) -> AppResult<Json<Vec<SessionResource>>> {
    let sessions = session::Entity::find_active_by_user(&ctx.db, auth.user.id).await?;
    Ok(Json(sessions.into_iter().map(SessionResource::from).collect()))
}

/// 吊销指定会话
#[utoipa::path(
    post,
    path = "/v1/auth/revoke-session",
    summary = "吊销指定会话",
    description = "按 token 或会话 ID 吊销",
    request_body = RevokeSessionRequest,
    responses(
        (status = 200, description = "会话已吊销", body = StatusResource)
    ),
    security(
        ("bearer_auth" = [])
    ),
    tag = TAG_SESSION
)]
#[debug_handler]
pub async fn revoke_session(
    State(ctx): State<AppContext>,
    auth: AuthSession,
    ValidJson(params): ValidJson<RevokeSessionRequest>,
) -> AppResult<Json<StatusResource>> {
    let revoked = if let Some(ref token) = params.token {
        session::Entity::revoke_by_token_for_user(&ctx.db, token, auth.user.id).await?
    } else if let Some(ref id_raw) = params.id {
        let session_id = AppError::parse_uuid(id_raw, "id")?;
        session::Entity::revoke_by_id_for_user(&ctx.db, session_id, auth.user.id).await?
    } else {
        return Err(AppError::bad_request("Missing token or session id"));
    };

    if !revoked {
        return Err(AppError::not_found("Session not found"));
    }
    Ok(Json(StatusResource::ok()))
}

/// 吊销其他所有活跃会话
#[utoipa::path(
    post,
    path = "/v1/auth/revoke-other-sessions",
    summary = "吊销其他所有活跃会话",
    description = "吊销其他所有会话",
    responses(
        (status = 200, description = "其他会话已全部吊销", body = StatusResource)
    ),
    security(
        ("bearer_auth" = [])
    ),
    tag = TAG_SESSION
)]
#[debug_handler]
pub async fn revoke_other_sessions(
    State(ctx): State<AppContext>,
    auth: AuthSession,
) -> AppResult<Json<StatusResource>> {
    session::Entity::revoke_other_sessions(&ctx.db, auth.user.id, &auth.token).await?;
    Ok(Json(StatusResource::ok()))
}

/// 切换并激活目标会话 (Multi-session)
#[utoipa::path(
    post,
    path = "/v1/auth/multi-session/set-active",
    summary = "激活切换目标会话",
    description = "切换活跃会话",
    request_body = SetActiveSessionRequest,
    responses(
        (status = 200, description = "激活会话成功", body = SessionResource)
    ),
    security(
        ("bearer_auth" = [])
    ),
    tag = TAG_SESSION
)]
#[debug_handler]
pub async fn set_active_session(
    State(ctx): State<AppContext>,
    auth: AuthSession,
    ValidJson(params): ValidJson<SetActiveSessionRequest>,
) -> AppResult<Response> {
    let target = session::Entity::find_valid_by_token(&ctx.db, &params.session_token)
        .await?
        .filter(|s| s.user_id == auth.user.id)
        .ok_or_else(|| AppError::not_found("Session not found"))?;

    Ok(respond_with_session_cookie(
        &ctx,
        StatusCode::OK,
        &params.session_token,
        SessionResource::from(target),
    ))
}
