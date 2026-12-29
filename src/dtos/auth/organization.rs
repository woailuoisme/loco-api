use chrono::{DateTime, FixedOffset};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use validator::Validate;

use crate::models::organization;

use super::*;

/// 创建组织请求参数 [Request DTO]
#[derive(Debug, Clone, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateOrganizationRequest {
    #[validate(length(min = 1, max = 100, message = "Organization name is required"))]
    pub name: String,
    #[validate(length(min = 1, max = 100, message = "Organization slug is required"))]
    pub slug: String,
    #[validate(custom(function = "super::validate_http_url"))]
    pub logo: Option<String>,
    pub metadata: Option<serde_json::Value>,
}

/// 更新组织数据包
#[derive(Debug, Clone, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateOrganizationDataRequest {
    #[validate(length(min = 1, max = 100))]
    pub name: Option<String>,
    #[validate(length(min = 1, max = 100))]
    pub slug: Option<String>,
    #[validate(custom(function = "super::validate_http_url"))]
    pub logo: Option<String>,
    pub metadata: Option<serde_json::Value>,
}

/// 更新组织请求参数 [Request DTO]
#[derive(Debug, Clone, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateOrganizationRequest {
    #[serde(alias = "organization_id")]
    #[validate(length(min = 1, message = "organizationId is required"))]
    pub organization_id: String,
    #[validate(length(min = 1, max = 100))]
    pub name: Option<String>,
    #[validate(length(min = 1, max = 100))]
    pub slug: Option<String>,
    #[validate(custom(function = "super::validate_http_url"))]
    pub logo: Option<String>,
    pub metadata: Option<serde_json::Value>,
    #[validate(nested)]
    pub data: Option<UpdateOrganizationDataRequest>,
}

/// 获取组织详情查询参数 [Request DTO]
#[derive(Debug, Clone, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetFullOrganizationQuery {
    #[serde(alias = "organization_id")]
    pub organization_id: Option<String>,
    #[serde(alias = "organization_slug")]
    pub organization_slug: Option<String>,
}

/// 设置当前激活组织请求参数 [Request DTO]
#[derive(Debug, Clone, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetActiveOrganizationRequest {
    #[serde(alias = "organization_id")]
    pub organization_id: Option<String>,
}

/// 删除组织请求参数 [Request DTO]
#[derive(Debug, Clone, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeleteOrganizationRequest {
    #[serde(alias = "organization_id")]
    #[validate(length(min = 1, message = "organizationId 不能为空"))]
    pub organization_id: String,
}

/// 组织详情响应数据对象 [Response DTO]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OrganizationResource {
    pub id: String,
    pub name: String,
    pub slug: String,
    pub logo: Option<String>,
    pub metadata: Option<serde_json::Value>,
    pub created_at: DateTime<FixedOffset>,
}

impl From<organization::Model> for OrganizationResource {
    fn from(m: organization::Model) -> Self {
        Self {
            id: m.id.to_string(),
            name: m.name,
            slug: m.slug,
            logo: m.logo,
            metadata: m.metadata,
            created_at: m.created_at,
        }
    }
}

/// 完整组织架构详情响应数据对象 [Response DTO]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FullOrganizationResource {
    #[serde(flatten)]
    pub organization: OrganizationResource,
    pub members: Vec<MemberResource>,
    pub invitations: Vec<InvitationResource>,
}
