use axum::http::{HeaderMap, StatusCode};
use loco_rs::prelude::*;

use crate::{
    common::consts::openapi::TAG_ADMIN,
    controllers::extractors::{AdminUser, AuthSession},
    dtos::{
        auth::*,
        common::{PaginatedResource, ValidJson, ValidQuery},
    },
    errors::{AppError, AppResult},
    models::{session, user},
};

use super::cookie::*;

/// 管理员设置用户平台角色
#[utoipa::path(
    post,
    path = "/v1/auth/admin/set-role",
    summary = "设置用户全局角色",
    description = "修改用户全局角色",
    request_body = AuthAdminSetRoleRequest,
    responses(
        (status = 200, description = "修改成功", body = UserResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ADMIN
)]
#[debug_handler]
pub async fn admin_set_role(
    State(ctx): State<AppContext>,
    admin: AdminUser,
    ValidJson(params): ValidJson<AuthAdminSetRoleRequest>,
) -> AppResult<Json<UserResource>> {
    let target_id = AppError::parse_uuid(&params.user_id, "userId")?;
    let updated = user::Entity::admin_set_role(&ctx.db, admin.0.id, target_id, params.role).await?;
    Ok(Json(UserResource::from(updated)))
}

/// 管理员封禁用户
#[utoipa::path(
    post,
    path = "/v1/auth/admin/ban-user",
    summary = "封禁指定用户",
    description = "封禁用户并撤销其会话",
    request_body = AuthAdminBanUserRequest,
    responses(
        (status = 200, description = "封禁成功", body = UserResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ADMIN
)]
#[debug_handler]
pub async fn admin_ban_user(
    State(ctx): State<AppContext>,
    admin: AdminUser,
    ValidJson(params): ValidJson<AuthAdminBanUserRequest>,
) -> AppResult<Json<UserResource>> {
    let target_id = AppError::parse_uuid(&params.user_id, "userId")?;
    let updated = user::Entity::admin_ban_user(
        &ctx.db,
        admin.0.id,
        target_id,
        params.ban_reason.as_deref(),
        params.ban_expires_in,
    )
    .await?;
    Ok(Json(UserResource::from(updated)))
}

/// 管理员解除用户封禁
#[utoipa::path(
    post,
    path = "/v1/auth/admin/unban-user",
    summary = "解封指定用户",
    description = "解除用户封禁",
    request_body = AuthAdminUnbanUserRequest,
    responses(
        (status = 200, description = "解封成功", body = UserResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ADMIN
)]
#[debug_handler]
pub async fn admin_unban_user(
    State(ctx): State<AppContext>,
    _admin: AdminUser,
    ValidJson(params): ValidJson<AuthAdminUnbanUserRequest>,
) -> AppResult<Json<UserResource>> {
    let target_id = AppError::parse_uuid(&params.user_id, "userId")?;
    let target = user::Entity::find_by_id(&ctx.db, target_id)
        .await?
        .ok_or_else(|| AppError::not_found("User not found"))?;
    let updated = target.set_banned(&ctx.db, false, None, None).await?;
    Ok(Json(UserResource::from(updated)))
}

/// 管理员模拟目标用户登录 (Impersonation)
#[utoipa::path(
    post,
    path = "/v1/auth/admin/impersonate-user",
    summary = "模拟用户身份登录",
    description = "创建模拟身份会话",
    request_body = AuthAdminImpersonateUserRequest,
    responses(
        (status = 200, description = "模拟成功", body = AuthResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ADMIN
)]
#[debug_handler]
pub async fn admin_impersonate_user(
    State(ctx): State<AppContext>,
    admin: AdminUser,
    headers: HeaderMap,
    ValidJson(params): ValidJson<AuthAdminImpersonateUserRequest>,
) -> AppResult<Response> {
    let target_id = AppError::parse_uuid(&params.user_id, "userId")?;
    let target = user::Entity::find_by_id(&ctx.db, target_id)
        .await?
        .ok_or_else(|| AppError::not_found("Target user not found"))?;
    if target.is_banned() {
        return Err(AppError::bad_request("Cannot impersonate a banned user"));
    }

    let (ip, ua) = extract_client_info(&ctx, &headers);
    let (new_session, raw_token) =
        session::Entity::create_impersonated_session(&ctx.db, target.id, admin.0.id, ip, ua).await?;
    let res = AuthResource {
        token: raw_token.clone(),
        user: UserResource::from(target),
        session: Some(SessionResource::from(new_session)),
    };
    Ok(respond_with_session_cookie(&ctx, StatusCode::OK, &raw_token, res))
}

/// 退出模拟身份并恢复管理员会话（当前会话用户为被模拟用户，不可使用 `AdminUser` 提取器）
#[utoipa::path(
    post,
    path = "/v1/auth/admin/stop-impersonating",
    summary = "停止模拟并恢复原身份",
    description = "吊销模拟会话并重新签发管理员会话",
    responses(
        (status = 200, description = "恢复成功", body = AuthResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ADMIN
)]
#[debug_handler]
pub async fn admin_stop_impersonating(
    State(ctx): State<AppContext>,
    auth: AuthSession,
    headers: HeaderMap,
) -> AppResult<Response> {
    let (ip, ua) = extract_client_info(&ctx, &headers);
    let res = session::Entity::stop_impersonating(&ctx.db, &auth.session, ip, ua).await?;
    let token = res.token.clone();
    Ok(respond_with_session_cookie(&ctx, StatusCode::OK, &token, res))
}

/// 管理员分页获取用户列表
#[utoipa::path(
    get,
    path = "/v1/auth/admin/list-users",
    summary = "获取全平台用户列表",
    description = "分页查询所有用户",
    params(AuthAdminListUsersQuery),
    responses(
        (status = 200, description = "获取成功", body = PaginatedResource<UserResource>)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ADMIN
)]
#[debug_handler]
pub async fn admin_list_users(
    State(ctx): State<AppContext>,
    _admin: AdminUser,
    ValidQuery(query): ValidQuery<AuthAdminListUsersQuery>,
) -> AppResult<Json<PaginatedResource<UserResource>>> {
    let limit = query.limit.unwrap_or(10).clamp(1, 100);
    let offset = query.offset.unwrap_or(0);
    let (users, total) =
        user::Entity::find_all_paginated(&ctx.db, limit, offset, query.search_value.as_deref()).await?;
    let items: Vec<UserResource> = users.into_iter().map(UserResource::from).collect();
    let page = (offset / limit).saturating_add(1);
    Ok(Json(PaginatedResource::new(items, total, page, limit)))
}

/// 管理员软删除用户并撤销其凭据与活跃会话
#[utoipa::path(
    post,
    path = "/v1/auth/admin/remove-user",
    summary = "软删用户",
    description = "软删用户并撤销全部凭据与活跃会话",
    request_body = AuthAdminRemoveUserRequest,
    responses(
        (status = 200, description = "删除成功", body = StatusResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ADMIN
)]
#[debug_handler]
pub async fn admin_remove_user(
    State(ctx): State<AppContext>,
    admin: AdminUser,
    ValidJson(params): ValidJson<AuthAdminRemoveUserRequest>,
) -> AppResult<Json<StatusResource>> {
    let target_id = AppError::parse_uuid(&params.user_id, "userId")?;
    user::Entity::admin_soft_delete_with_cleanup(&ctx.db, admin.0.id, target_id).await?;
    Ok(Json(StatusResource::ok()))
}
