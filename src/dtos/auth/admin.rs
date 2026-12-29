use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};
use validator::Validate;

use crate::models::user::UserRole;

/// Auth 插件侧：管理员设置用户角色请求参数
#[derive(Debug, Clone, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuthAdminSetRoleRequest {
    #[serde(alias = "user_id")]
    #[validate(length(min = 1, message = "userId is required"))]
    pub user_id: String,
    pub role: UserRole,
}

/// Auth 插件侧：管理员封禁用户请求参数
#[derive(Debug, Clone, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuthAdminBanUserRequest {
    #[serde(alias = "user_id")]
    #[validate(length(min = 1, message = "userId is required"))]
    pub user_id: String,
    #[serde(alias = "ban_reason")]
    #[validate(length(max = 500))]
    pub ban_reason: Option<String>,
    #[serde(alias = "ban_expires_in")]
    #[validate(range(min = 1_i64, max = 3_153_600_000_i64))]
    pub ban_expires_in: Option<i64>,
}

/// Auth 插件侧：管理员解封用户请求参数
#[derive(Debug, Clone, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuthAdminUnbanUserRequest {
    #[serde(alias = "user_id")]
    #[validate(length(min = 1, message = "userId is required"))]
    pub user_id: String,
}

/// Auth 插件侧：管理员模拟用户请求参数
#[derive(Debug, Clone, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuthAdminImpersonateUserRequest {
    #[serde(alias = "user_id")]
    #[validate(length(min = 1, message = "userId is required"))]
    pub user_id: String,
}

/// Auth 插件侧：管理员用户列表查询参数（去除未实现的死参数）
#[derive(Debug, Clone, Deserialize, Validate, IntoParams, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuthAdminListUsersQuery {
    #[serde(alias = "search_value")]
    pub search_value: Option<String>,
    pub limit: Option<u64>,
    pub offset: Option<u64>,
}

/// Auth 插件侧：管理员软删用户请求参数
#[derive(Debug, Clone, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuthAdminRemoveUserRequest {
    #[serde(alias = "user_id")]
    #[validate(length(min = 1, message = "userId is required"))]
    pub user_id: String,
}
