//! # 管理端用户 Excel 批量导入导出 IO 编排模块

use std::str::FromStr;

use bytes::Bytes;
use loco_rs::prelude::*;

use crate::{
    common::excel::{Excel, ExportOptions, ImportResult, export_chunked_to_file, spawn_excel_blocking},
    dtos::admin::{AdminListUsersQuery, AdminUserResource, UserImportError, UserImportRow, UserImportSummary},
    errors::{AppError, AppResult},
    models::user::{AdminUserQueryParams, Entity as UserEntity, UserRole},
};

/// 导出用户列表为带 `0600` 权限的 Excel 临时文件（使用 `find_admin_page` 免除每页 `COUNT(*)`）。
///
/// 出错时立即删除临时文件；成功返回后须交由 `ExcelResponse::download_temp_file_async` 流式下载并回收。
pub async fn export_excel(
    db: &DatabaseConnection,
    query: &AdminListUsersQuery,
) -> AppResult<(std::path::PathBuf, usize)> {
    let db = db.clone();
    let handle = tokio::runtime::Handle::current();

    let search = query.search.clone();
    let role = query.role.map(|r| r.as_str().to_string());
    let banned = query.banned;
    let sort_by = query.sort_by.clone();
    let include_deleted = query.include_deleted;

    let tmp_path = std::env::temp_dir().join(format!("locos-users-{}.xlsx", uuid::Uuid::now_v7().simple()));
    let write_path = tmp_path.clone();

    let result = spawn_excel_blocking(move || {
        let options = ExportOptions::default();
        export_chunked_to_file::<AdminUserResource, _>(
            |page, page_size| {
                let db = db.clone();
                let search = search.clone();
                let role = role.clone();
                let sort_by = sort_by.clone();
                handle.block_on(async move {
                    let params = AdminUserQueryParams {
                        page_size: page_size as u64,
                        offset: ((page - 1) * page_size) as u64,
                        search: search.as_deref(),
                        role: role.as_deref(),
                        banned,
                        sort_by: sort_by.as_deref(),
                        include_deleted,
                    };
                    UserEntity::find_admin_page(&db, &params)
                        .await
                        .map(|users| users.into_iter().map(AdminUserResource::from).collect())
                        .map_err(|e| {
                            tracing::error!(error = %e, "导出用户分页查询失败");
                            Error::InternalServerError
                        })
                })
            },
            &write_path,
            &options,
        )
    })
    .await;

    let total = match result {
        Ok(total) => total,
        Err(err) => {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            tracing::error!(error = %err, "Excel 导出任务失败");
            return Err(AppError::internal("Failed to export users"));
        }
    };

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(err) = tokio::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o600)).await {
            tracing::warn!(error = %err, path = %tmp_path.display(), "无法收紧导出临时文件权限");
        }
    }

    tracing::info!(rows = total, "Admin users exported to temporary Excel file");
    Ok((tmp_path, total))
}

/// 从 Excel 批量导入用户（预检 `find_existing_emails` + 文件内去重，消除 N+1 预查并保留准确行号）
pub async fn import_excel(db: &DatabaseConnection, bytes: Bytes) -> AppResult<UserImportSummary> {
    let result: ImportResult<UserImportRow> = spawn_excel_blocking(move || Excel::import::<UserImportRow>(bytes))
        .await
        .map_err(|e| AppError::bad_request(format!("Excel parse failed: {e}")))?;

    let mut errors: Vec<UserImportError> = result
        .errors
        .into_iter()
        .map(|e| UserImportError {
            line: e.line as u64,
            column: e.column,
            raw_value: e.raw_value,
            message: e.message,
        })
        .collect();

    let all_emails: Vec<String> = result.valid_rows.iter().map(|r| r.email.clone()).collect();
    let mut seen_emails = UserEntity::find_existing_emails(db, &all_emails).await?;
    let mut created = 0_u64;

    for row in result.valid_rows {
        let normalized = row.email.trim().to_lowercase();
        if !seen_emails.insert(normalized.clone()) {
            errors.push(UserImportError {
                line: 0,
                column: "email".to_string(),
                raw_value: row.email,
                message: "Email already exists or duplicated in file".to_string(),
            });
            continue;
        }

        let role = match row.role.as_deref() {
            Some(raw) => match UserRole::from_str(raw) {
                Ok(r) => Some(r),
                Err(msg) => {
                    errors.push(UserImportError {
                        line: 0,
                        column: "role".to_string(),
                        raw_value: raw.to_string(),
                        message: msg,
                    });
                    continue;
                }
            },
            None => None,
        };

        match UserEntity::admin_create_user(db, &normalized, &row.name, role, None, false).await {
            Ok(_) => created += 1,
            Err(err) => errors.push(UserImportError {
                line: 0,
                column: "email".to_string(),
                raw_value: row.email,
                message: err.message().to_string(),
            }),
        }
    }

    Ok(UserImportSummary {
        created,
        failed: errors.len() as u64,
        errors,
    })
}
