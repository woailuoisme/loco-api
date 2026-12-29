//! 管理端用户接口 (Admin User Endpoints)
//!
//! 全部端点要求管理员身份 ([`AdminUser`] 提取器)，路径挂载于 `/v1/admin/users`。

use axum::http::StatusCode;
use loco_rs::prelude::*;

use crate::{
    common::{consts::openapi::TAG_ADMIN, excel::ExcelResponse},
    controllers::extractors::AdminUser,
    dtos::{
        admin::{
            AdminBanUserRequest, AdminCreateUserRequest, AdminListUsersQuery, AdminUpdateUserRequest,
            AdminUserResource, IncludeDeletedQuery, NullableString, UserImportSummary,
        },
        common::{PaginatedResource, ValidJson, ValidQuery},
    },
    errors::{AppError, AppResult},
    models::user::{AdminUserQueryParams, Entity as UserEntity},
    services::admin::user as admin_user_service,
};

async fn read_uploaded_file_bytes(multipart: &mut Multipart, field_name: &str) -> AppResult<bytes::Bytes> {
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| AppError::bad_request(format!("Failed to parse upload form: {e}")))?
    {
        if field.name() == Some(field_name) {
            let data = crate::common::utils::upload::UploadUtil::read_field_bounded(
                &mut field,
                crate::common::consts::storage::DEFAULT_MAX_FILE_SIZE,
            )
            .await
            .map_err(|e| AppError::bad_request(format!("Failed to read uploaded file: {e}")))?;
            return Ok(bytes::Bytes::from(data));
        }
    }
    Err(AppError::bad_request(format!("Missing '{field_name}' field")))
}

/// 分页检索用户列表
#[utoipa::path(
    get,
    path = "/v1/admin/users",
    summary = "分页检索用户",
    description = "分页检索用户列表",
    params(AdminListUsersQuery),
    responses(
        (status = 200, description = "查询成功", body = PaginatedResource<AdminUserResource>)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ADMIN
)]
#[debug_handler]
pub async fn list(
    State(ctx): State<AppContext>,
    _admin: AdminUser,
    ValidQuery(query): ValidQuery<AdminListUsersQuery>,
) -> AppResult<Json<PaginatedResource<AdminUserResource>>> {
    let pagination = query.pagination();
    let role = query.role.map(|r| r.as_str().to_string());
    let params = AdminUserQueryParams {
        page_size: pagination.page_size(),
        offset: pagination.offset(),
        search: query.search.as_deref(),
        role: role.as_deref(),
        banned: query.banned,
        sort_by: query.sort_by.as_deref(),
        include_deleted: query.include_deleted,
    };
    let (users, total) = UserEntity::find_all_admin_paginated(&ctx.db, &params).await?;
    let items: Vec<AdminUserResource> = users.into_iter().map(AdminUserResource::from).collect();
    Ok(Json(PaginatedResource::new(
        items,
        total,
        pagination.page(),
        pagination.page_size(),
    )))
}

/// 查询用户详情
#[utoipa::path(
    get,
    path = "/v1/admin/users/{id}",
    summary = "用户详情",
    description = "查询指定用户详情",
    params(
        ("id" = String, Path, description = "用户 ID"),
        IncludeDeletedQuery
    ),
    responses(
        (status = 200, description = "查询成功", body = AdminUserResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ADMIN
)]
#[debug_handler]
pub async fn get_one(
    State(ctx): State<AppContext>,
    _admin: AdminUser,
    Path(id): Path<String>,
    ValidQuery(query): ValidQuery<IncludeDeletedQuery>,
) -> AppResult<Json<AdminUserResource>> {
    let user_id = AppError::parse_uuid(&id, "id")?;
    let found = if query.include_deleted {
        UserEntity::find_by_id_with_deleted(&ctx.db, user_id).await?
    } else {
        UserEntity::find_by_id(&ctx.db, user_id).await?
    };
    let user = found.ok_or_else(|| AppError::not_found("User not found"))?;
    Ok(Json(AdminUserResource::from(user)))
}

/// 创建用户
#[utoipa::path(
    post,
    path = "/v1/admin/users",
    summary = "创建用户",
    description = "管理员创建用户",
    request_body = AdminCreateUserRequest,
    responses(
        (status = 201, description = "创建成功", body = AdminUserResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ADMIN
)]
#[debug_handler]
pub async fn create(
    State(ctx): State<AppContext>,
    _admin: AdminUser,
    ValidJson(params): ValidJson<AdminCreateUserRequest>,
) -> AppResult<(StatusCode, Json<AdminUserResource>)> {
    let created =
        UserEntity::admin_create_user(&ctx.db, &params.email, &params.name, params.role, params.image, false).await?;
    Ok((StatusCode::CREATED, Json(AdminUserResource::from(created))))
}

/// 局部更新用户
#[utoipa::path(
    patch,
    path = "/v1/admin/users/{id}",
    summary = "更新用户",
    description = "局部更新用户信息",
    params(("id" = String, Path, description = "用户 ID")),
    request_body = AdminUpdateUserRequest,
    responses(
        (status = 200, description = "更新成功", body = AdminUserResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ADMIN
)]
#[debug_handler]
pub async fn update(
    State(ctx): State<AppContext>,
    admin: AdminUser,
    Path(id): Path<String>,
    ValidJson(params): ValidJson<AdminUpdateUserRequest>,
) -> AppResult<Json<AdminUserResource>> {
    let user_id = AppError::parse_uuid(&id, "id")?;
    let mut target = UserEntity::find_by_id(&ctx.db, user_id)
        .await?
        .ok_or_else(|| AppError::not_found("User not found"))?;

    if let Some(role) = params.role {
        target = UserEntity::admin_set_role(&ctx.db, admin.0.id, user_id, role).await?;
    }

    let image_patch = params.image.map(NullableString::into_option);
    let updated = if params.name.is_some() || image_patch.is_some() || params.email_verified.is_some() {
        target
            .update_profile(&ctx.db, params.name, None, image_patch, params.email_verified)
            .await?
    } else {
        target
    };
    Ok(Json(AdminUserResource::from(updated)))
}

/// 注销用户 (软删除)
#[utoipa::path(
    delete,
    path = "/v1/admin/users/{id}",
    summary = "注销用户",
    description = "软删用户并撤销全部凭据与会话",
    params(("id" = String, Path, description = "用户 ID")),
    responses(
        (status = 204, description = "注销成功")
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ADMIN
)]
#[debug_handler]
pub async fn soft_delete(
    State(ctx): State<AppContext>,
    admin: AdminUser,
    Path(id): Path<String>,
) -> AppResult<StatusCode> {
    let user_id = AppError::parse_uuid(&id, "id")?;
    UserEntity::admin_soft_delete_with_cleanup(&ctx.db, admin.0.id, user_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// 封禁用户
#[utoipa::path(
    post,
    path = "/v1/admin/users/{id}/bans",
    summary = "封禁用户",
    description = "封禁用户并撤销其会话",
    params(("id" = String, Path, description = "用户 ID")),
    request_body = AdminBanUserRequest,
    responses(
        (status = 200, description = "封禁成功", body = AdminUserResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ADMIN
)]
#[debug_handler]
pub async fn ban(
    State(ctx): State<AppContext>,
    admin: AdminUser,
    Path(id): Path<String>,
    ValidJson(body): ValidJson<AdminBanUserRequest>,
) -> AppResult<Json<AdminUserResource>> {
    let target_id = AppError::parse_uuid(&id, "id")?;
    let banned = UserEntity::admin_ban_user(
        &ctx.db,
        admin.0.id,
        target_id,
        body.ban_reason.as_deref(),
        body.ban_expires_in,
    )
    .await?;
    Ok(Json(AdminUserResource::from(banned)))
}

/// 解封用户
#[utoipa::path(
    delete,
    path = "/v1/admin/users/{id}/bans",
    summary = "解封用户",
    description = "解除用户封禁状态",
    params(("id" = String, Path, description = "用户 ID")),
    responses(
        (status = 200, description = "解封成功", body = AdminUserResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ADMIN
)]
#[debug_handler]
pub async fn unban(
    State(ctx): State<AppContext>,
    _admin: AdminUser,
    Path(id): Path<String>,
) -> AppResult<Json<AdminUserResource>> {
    let target_id = AppError::parse_uuid(&id, "id")?;
    let target = UserEntity::find_by_id(&ctx.db, target_id)
        .await?
        .ok_or_else(|| AppError::not_found("User not found"))?;
    let unbanned = target.set_banned(&ctx.db, false, None, None).await?;
    Ok(Json(AdminUserResource::from(unbanned)))
}

/// 导出用户列表为 Excel
#[utoipa::path(
    get,
    path = "/v1/admin/users/export",
    summary = "导出用户",
    description = "导出用户列表为 xlsx",
    params(AdminListUsersQuery),
    responses(
        (status = 200, description = "导出成功", content_type = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ADMIN
)]
#[debug_handler]
pub async fn export(
    State(ctx): State<AppContext>,
    _admin: AdminUser,
    ValidQuery(query): ValidQuery<AdminListUsersQuery>,
) -> AppResult<ExcelResponse> {
    let (path, rows) = admin_user_service::export_excel(&ctx.db, &query).await?;
    tracing::info!(rows, "管理端导出用户 Excel");
    let filename = format!("users-{}.xlsx", chrono::Utc::now().format("%Y%m%d-%H%M%S"));
    let resp = ExcelResponse::download_temp_file_async(&path, filename)
        .await
        .map_err(|e| AppError::internal(format!("Failed to open exported temp file: {e}")))?;
    Ok(resp)
}

/// 从 Excel 批量导入用户
#[utoipa::path(
    post,
    path = "/v1/admin/users/import",
    summary = "导入用户",
    description = "上传 xlsx 批量导入用户（multipart/form-data，字段名 file）",
    request_body(content_type = "multipart/form-data", description = "包含 xlsx 文件的 file 表单字段"),
    responses(
        (status = 200, description = "导入完成", body = UserImportSummary)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ADMIN
)]
#[debug_handler]
pub async fn import(
    State(ctx): State<AppContext>,
    _admin: AdminUser,
    mut multipart: Multipart,
) -> AppResult<Json<UserImportSummary>> {
    let bytes = read_uploaded_file_bytes(&mut multipart, "file").await?;
    let summary = admin_user_service::import_excel(&ctx.db, bytes).await?;
    Ok(Json(summary))
}
