//! # 文件上传与下载 IO 编排模块
//!
//! 复用 `UploadUtil` 完成路径清洗、魔数校验、溢出保护，
//! 多文件上传失败时尽力回滚已写入的对象，并优先复用 `shared_store` 中的 `ImageDriver`。

use std::{path::Path as StdPath, sync::Arc};

use axum::extract::Multipart;
use loco_rs::app::AppContext;

use crate::{
    common::{
        media::{ImageDriver, MediaConfig},
        utils::upload::{UploadConfig, UploadUtil},
    },
    dtos::files::FileUploadResource,
    errors::{AppError, AppResult},
};

/// 尽力回滚本次请求中已成功写入的对象（防止部分失败泄漏孤儿文件）
async fn rollback_uploaded(ctx: &AppContext, keys: &[String]) {
    for key in keys {
        if let Err(err) = ctx.storage.delete(StdPath::new(key)).await {
            tracing::warn!(key = %key, error = %err, "上传回滚删除对象失败");
        }
    }
}

/// 使用默认安全白名单执行文件上传（排除 SVG/HTML/JS）
pub async fn upload(ctx: &AppContext, multipart: Multipart) -> AppResult<Vec<FileUploadResource>> {
    let safe_config = UploadConfig::default().allowed_extensions(&[
        "png", "jpg", "jpeg", "webp", "gif", "avif", "pdf", "txt", "csv", "xlsx", "xls", "docx", "doc", "zip", "mp3",
        "mp4",
    ]);
    upload_with_config(ctx, multipart, &safe_config).await
}

/// 使用自定义配置执行多文件上传（带 `checked_add` 总大小限制、魔数图片检测与失败回滚）
pub async fn upload_with_config(
    ctx: &AppContext,
    mut multipart: Multipart,
    config: &UploadConfig,
) -> AppResult<Vec<FileUploadResource>> {
    let mut uploaded_files = Vec::new();
    let mut uploaded_keys = Vec::new();
    let mut total_uploaded_bytes: usize = 0;

    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| AppError::bad_request(format!("Invalid multipart payload: {e}")))?
    {
        let raw_name_buf = field.file_name().map(ToString::to_string);
        let filename_cow = UploadUtil::sanitize_filename(raw_name_buf.as_deref());
        let content_type = field.content_type().map(ToString::to_string);

        if let Err(err) = UploadUtil::validate_file(&filename_cow, content_type.as_deref(), config) {
            rollback_uploaded(ctx, &uploaded_keys).await;
            return Err(AppError::bad_request(err.to_string()));
        }

        let bytes = match UploadUtil::read_field_bounded(&mut field, config.max_file_size).await {
            Ok(b) => b,
            Err(err) => {
                rollback_uploaded(ctx, &uploaded_keys).await;
                return Err(AppError::bad_request(err.to_string()));
            }
        };

        let file_size = bytes.len();
        if file_size == 0 {
            continue;
        }

        let Some(next_total) = total_uploaded_bytes.checked_add(file_size) else {
            rollback_uploaded(ctx, &uploaded_keys).await;
            return Err(AppError::bad_request("Total upload size overflow"));
        };
        if next_total > config.max_total_size {
            rollback_uploaded(ctx, &uploaded_keys).await;
            return Err(AppError::bad_request(format!(
                "Total upload size exceeds limit of {} bytes",
                config.max_total_size
            )));
        }
        total_uploaded_bytes = next_total;

        // 仅依据文件头魔数认定为安全栅格图片（杜绝伪造 Content-Type）
        let sniffed_image_mime = UploadUtil::sniff_safe_image_mime(&bytes);
        let key = UploadUtil::generate_storage_key(&filename_cow, &bytes, config);
        let content_bytes = bytes::Bytes::from(bytes);

        if let Err(err) = ctx.storage.upload(StdPath::new(&key), &content_bytes).await {
            tracing::error!(key = %key, error = %err, "Failed to write file to storage provider");
            rollback_uploaded(ctx, &uploaded_keys).await;
            return Err(AppError::internal("Failed to write file to storage provider"));
        }
        uploaded_keys.push(key.clone());

        let variants = sniffed_image_mime.map(|_| {
            if let Some(driver) = ctx.shared_store.get::<Arc<dyn ImageDriver>>() {
                driver.build_variants(&key)
            } else {
                MediaConfig::from_ctx(ctx).build_driver().build_variants(&key)
            }
        });

        uploaded_files.push(FileUploadResource {
            key,
            filename: filename_cow.into_owned(),
            size: file_size,
            content_type: sniffed_image_mime.map(ToString::to_string).or(content_type),
            variants,
        });
    }

    if uploaded_files.is_empty() {
        return Err(AppError::bad_request("No valid files were uploaded"));
    }

    Ok(uploaded_files)
}

/// 下载文件内容（区分路径非法 400、文件不存在 404 与存储后端故障 500）
pub async fn download(ctx: &AppContext, raw_key: &str) -> AppResult<(&'static str, Vec<u8>)> {
    let key = UploadUtil::sanitize_key(raw_key).map_err(|_| {
        tracing::warn!(key = %raw_key, "Blocked potential path traversal in file download");
        AppError::bad_request("Invalid file path key")
    })?;

    let path = StdPath::new(&key);
    let exists = ctx.storage.exists(path).await.map_err(|err| {
        tracing::error!(key = %key, error = %err, "Storage exists check failed");
        AppError::internal("Storage service unavailable")
    })?;
    if !exists {
        return Err(AppError::not_found("File not found"));
    }

    let bytes = ctx.storage.download(path).await.map_err(|err| {
        tracing::error!(key = %key, error = %err, "Storage download failed");
        AppError::internal("Failed to read file from storage provider")
    })?;

    let content_type = mime_guess::from_path(&key)
        .first_raw()
        .unwrap_or("application/octet-stream");

    Ok((content_type, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_upload_util_sanitize_key_via_file_service() {
        assert_eq!(
            UploadUtil::sanitize_key("uploads/2026/image.png").unwrap(),
            "uploads/2026/image.png"
        );
        assert!(UploadUtil::sanitize_key("/etc/passwd").is_err());
        assert!(UploadUtil::sanitize_key("uploads/../etc/passwd").is_err());
        assert!(UploadUtil::sanitize_key("..\\Windows\\System32").is_err());
    }
}
