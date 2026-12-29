//! 管理端用户管理 DTO (Admin User DTOs)

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use utoipa::{IntoParams, ToSchema};
use validator::Validate;

use crate::{
    dtos::{
        auth::{UserResource, validate_http_url},
        common::PaginationRequest,
    },
    models::user::UserRole,
};

/// PATCH 三态语义下的可置空字符串字段（替代 `Option<Option<String>>`）
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(untagged)]
pub enum NullableString {
    Value(String),
    Null,
}

impl NullableString {
    #[must_use]
    pub fn into_option(self) -> Option<String> {
        match self {
            Self::Null => None,
            Self::Value(v) => Some(v),
        }
    }
}

fn deserialize_nullable<'de, D>(deserializer: D) -> Result<Option<NullableString>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    NullableString::deserialize(deserializer).map(Some)
}

fn validate_nullable_http_url(val: &NullableString) -> Result<(), validator::ValidationError> {
    match val {
        NullableString::Null => Ok(()),
        NullableString::Value(s) => validate_http_url(s),
    }
}

/// 详情查询的可选软删开关 Query 参数
#[derive(Debug, Clone, Copy, Default, Deserialize, Validate, IntoParams, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct IncludeDeletedQuery {
    #[serde(default)]
    pub include_deleted: bool,
}

/// 管理端用户列表查询参数
#[derive(Debug, Clone, Serialize, Deserialize, Validate, IntoParams, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminListUsersQuery {
    pub page: Option<u64>,
    pub page_size: Option<u64>,
    pub search: Option<String>,
    pub role: Option<UserRole>,
    pub banned: Option<bool>,
    pub sort_by: Option<String>,
    #[serde(default)]
    pub include_deleted: bool,
}

impl AdminListUsersQuery {
    #[must_use]
    pub fn pagination(&self) -> PaginationRequest {
        PaginationRequest::new(self.page, self.page_size)
    }
}

/// 管理端创建用户请求（强类型 `UserRole` + URL scheme 校验）
#[derive(Debug, Clone, Serialize, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminCreateUserRequest {
    #[validate(email(message = "Invalid email format"), length(max = 255))]
    pub email: String,
    #[validate(length(min = 1, max = 100, message = "Name must be between 1 and 100 characters"))]
    pub name: String,
    pub role: Option<UserRole>,
    #[validate(custom(function = "validate_http_url"))]
    pub image: Option<String>,
}

/// 管理端更新用户请求 (PATCH 局部更新)
#[derive(Debug, Clone, Default, Serialize, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminUpdateUserRequest {
    #[validate(length(min = 1, max = 100))]
    pub name: Option<String>,
    pub role: Option<UserRole>,
    #[serde(default, deserialize_with = "deserialize_nullable")]
    #[validate(custom(function = "validate_nullable_http_url"))]
    pub image: Option<NullableString>,
    pub email_verified: Option<bool>,
}

/// 管理端封禁用户请求体
#[derive(Debug, Clone, Default, Serialize, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminBanUserRequest {
    #[validate(length(max = 500))]
    pub ban_reason: Option<String>,
    #[validate(range(min = 1_i64, max = 3_153_600_000_i64))]
    pub ban_expires_in: Option<i64>,
}

/// 管理端用户资源（通过 `flatten` 复用 `UserResource`，消除 11 个重复字段）
#[derive(Debug, Clone, Serialize, Deserialize, TS, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminUserResource {
    #[serde(flatten)]
    pub user: UserResource,
    pub ban_reason: Option<String>,
    #[ts(type = "string | null")]
    pub ban_expires: Option<chrono::DateTime<chrono::FixedOffset>>,
    #[ts(type = "string | null")]
    pub last_login_at: Option<chrono::DateTime<chrono::FixedOffset>>,
    #[ts(type = "string | null")]
    pub deleted_at: Option<chrono::DateTime<chrono::FixedOffset>>,
}

impl From<crate::models::user::Model> for AdminUserResource {
    fn from(u: crate::models::user::Model) -> Self {
        let ban_reason = u.ban_reason.clone();
        let ban_expires = u.ban_expires;
        let last_login_at = u.last_login_at;
        let deleted_at = u.deleted_at;
        Self {
            user: UserResource::from(u),
            ban_reason,
            ban_expires,
            last_login_at,
            deleted_at,
        }
    }
}

/// Excel 导入行（强类型 `Validate` 将在 `imports/user.rs` 中强制执行）
#[derive(Debug, Clone, Serialize, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UserImportRow {
    #[validate(email(message = "Invalid email format"), length(max = 255))]
    pub email: String,
    #[validate(length(min = 1, max = 100))]
    pub name: String,
    #[validate(length(max = 50))]
    pub role: Option<String>,
}

/// Excel 导入结果摘要
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UserImportSummary {
    pub created: u64,
    pub failed: u64,
    pub errors: Vec<UserImportError>,
}

/// Excel 导入失败明细
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UserImportError {
    pub line: u64,
    pub column: String,
    pub raw_value: String,
    pub message: String,
}
