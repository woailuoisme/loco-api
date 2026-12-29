//! 后台管理员认证接口 (Admin Auth Endpoints)
//!
//! 挂载于 `/v1/admin/auth/*`，受专用严格限流保护 (见
//! [`admin_login_rate_limit_layer`](crate::setup::middleware::rate_limit::admin_login_rate_limit_layer))。

use axum::http::HeaderMap;
use loco_rs::prelude::*;
use secrecy::ExposeSecret;

use crate::{
    common::consts::openapi::TAG_ADMIN,
    controllers::{
        auth::cookie::{extract_client_info, format_sign_in_result, respond_clearing_session_no_content},
        extractors::AdminUser,
    },
    dtos::{
        admin::{AdminLoginRequest, AdminMeResource, AdminUserResource},
        auth::{SessionResource, SignInResponse},
        common::ValidJson,
    },
    errors::AppResult,
    models::session,
};

/// 后台管理员登录
#[utoipa::path(
    post,
    path = "/v1/admin/auth/login",
    summary = "后台登录",
    description = "管理员账号密码登录（开启 2FA 时返回 Challenge）",
    request_body = AdminLoginRequest,
    responses(
        (status = 200, description = "登录成功或需要两步验证", body = SignInResponse)
    ),
    tag = TAG_ADMIN
)]
#[debug_handler]
pub async fn login(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    ValidJson(params): ValidJson<AdminLoginRequest>,
) -> AppResult<Response> {
    let (ip, ua) = extract_client_info(&ctx, &headers);
    let res =
        session::Entity::sign_in_with_password(&ctx.db, &params.email, params.password.expose_secret(), true, ip, ua)
            .await?;
    Ok(format_sign_in_result(&ctx, res, None))
}

/// 后台管理员登出
#[utoipa::path(
    post,
    path = "/v1/admin/auth/logout",
    summary = "后台登出",
    description = "吊销当前会话并清除 Cookie",
    responses(
        (status = 204, description = "登出成功")
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ADMIN
)]
#[debug_handler]
pub async fn logout(State(ctx): State<AppContext>, admin: AdminUser) -> AppResult<Response> {
    session::Entity::revoke_by_token(&ctx.db, &admin.2).await?;
    Ok(respond_clearing_session_no_content(&ctx))
}

/// 获取当前管理员信息
#[utoipa::path(
    get,
    path = "/v1/admin/auth/me",
    summary = "当前管理员",
    description = "返回当前管理员信息与会话详情",
    responses(
        (status = 200, description = "获取成功", body = AdminMeResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ADMIN
)]
#[debug_handler(state = AppContext)]
pub async fn me(admin: AdminUser) -> AppResult<Json<AdminMeResource>> {
    Ok(Json(AdminMeResource {
        user: AdminUserResource::from(admin.0),
        session: SessionResource::from(admin.1),
    }))
}
