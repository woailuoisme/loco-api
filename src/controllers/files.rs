//! # 文件上传与下载控制器 (Files Controller)

use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use loco_rs::prelude::*;

use crate::{
    common::consts::{api::API_PREFIX, openapi::TAG_FILES},
    controllers::extractors::AuthSession,
    dtos::files::FileUploadResource,
    errors::AppResult,
    services::file as file_service,
};

/// 单文件/多文件上传接口
#[utoipa::path(
    post,
    path = "/v1/files",
    summary = "上传文件",
    description = "上传单个或多个文件（multipart/form-data）",
    request_body(content_type = "multipart/form-data", description = "一个或多个待上传文件字段"),
    responses(
        (status = 201, description = "上传成功", body = Vec<FileUploadResource>)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_FILES
)]
#[debug_handler]
pub async fn upload(
    _auth: AuthSession,
    State(ctx): State<AppContext>,
    multipart: Multipart,
) -> AppResult<(StatusCode, Json<Vec<FileUploadResource>>)> {
    let uploaded_files = file_service::upload(&ctx, multipart).await?;
    Ok((StatusCode::CREATED, Json(uploaded_files)))
}

/// 获取文件内容/下载接口
#[utoipa::path(
    get,
    path = "/v1/files/{*key}",
    summary = "获取/下载文件",
    description = "根据文件 Key 获取文件内容",
    params(
        ("key" = String, Path, description = "文件相对路径 Key")
    ),
    responses(
        (status = 200, description = "获取成功")
    ),
    security(("bearer_auth" = [])),
    tag = TAG_FILES
)]
#[debug_handler]
pub async fn get_file(
    _auth: AuthSession,
    State(ctx): State<AppContext>,
    Path(key): Path<String>,
) -> AppResult<Response> {
    let (content_type, bytes) = file_service::download(&ctx, &key).await?;

    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );

    // 仅允许安全栅格图片内联预览，其余格式一律强制作为附件下载，防止同源 Stored XSS
    let is_safe_inline_image = matches!(
        content_type,
        "image/png" | "image/jpeg" | "image/webp" | "image/gif" | "image/avif"
    );
    if !is_safe_inline_image {
        headers.insert(header::CONTENT_DISPOSITION, HeaderValue::from_static("attachment"));
    }

    Ok((StatusCode::OK, headers, bytes).into_response())
}

pub fn routes(trust_proxy: bool) -> Routes {
    Routes::new()
        .prefix(&format!("{API_PREFIX}/files"))
        .add("", post(upload))
        .add("/{*key}", get(get_file))
        .layer(crate::setup::middleware::rate_limit::api_rate_limit_layer(trust_proxy))
}
