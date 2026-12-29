use chrono::{DateTime, FixedOffset};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use utoipa::ToSchema;

use crate::{
    common::config::is_http_url,
    models::{session, user},
};

use super::*;

/// 通用密码最小长度校验（`SignUpEmailRequest` 与 `ResetPasswordEmailOtpRequest` 共用）
pub(crate) fn validate_password_min_len(password: &SecretString) -> Result<(), validator::ValidationError> {
    if password.expose_secret().chars().count() < 6 {
        let mut err = validator::ValidationError::new("length");
        err.message = Some("Password must be at least 6 characters".into());
        return Err(err);
    }
    Ok(())
}

/// 通用 `http`/`https` URL 自定义校验器（防 `javascript:` / `data:` 注入）
pub(crate) fn validate_http_url(raw: &str) -> Result<(), validator::ValidationError> {
    if is_http_url(raw) {
        Ok(())
    } else {
        let mut err = validator::ValidationError::new("url");
        err.message = Some("Must be a valid http or https URL".into());
        Err(err)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 响应数据对象 (Response Resource DTOs)
// ─────────────────────────────────────────────────────────────────────────────

/// 用户信息响应数据对象 [Response DTO]
#[derive(Debug, Clone, Serialize, Deserialize, TS, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UserResource {
    pub id: String,
    pub name: String,
    pub email: String,
    pub email_verified: bool,
    pub image: Option<String>,
    pub role: String,
    pub banned: bool,
    pub last_login_method: Option<String>,
    pub two_factor_enabled: bool,
    #[ts(type = "string")]
    pub created_at: DateTime<FixedOffset>,
    #[ts(type = "string")]
    pub updated_at: DateTime<FixedOffset>,
}

impl From<user::Model> for UserResource {
    fn from(m: user::Model) -> Self {
        Self {
            id: m.id.to_string(),
            name: m.name,
            email: m.email,
            email_verified: m.email_verified,
            image: m.image,
            role: m.role,
            banned: m.banned,
            last_login_method: m.last_login_method,
            two_factor_enabled: m.two_factor_enabled,
            created_at: m.created_at,
            updated_at: m.updated_at,
        }
    }
}

/// 持久化会话响应数据对象 [Response DTO]（绝不回传 session token 或哈希）
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionResource {
    pub id: String,
    pub user_id: String,
    pub expires_at: DateTime<FixedOffset>,
    pub ip_address: Option<String>,
    pub user_agent: Option<String>,
    pub active_organization_id: Option<String>,
    pub impersonated_by: Option<String>,
    pub created_at: DateTime<FixedOffset>,
    pub updated_at: DateTime<FixedOffset>,
}

impl From<session::Model> for SessionResource {
    fn from(s: session::Model) -> Self {
        Self {
            id: s.id.to_string(),
            user_id: s.user_id.to_string(),
            expires_at: s.expires_at,
            ip_address: s.ip_address,
            user_agent: s.user_agent,
            active_organization_id: s.active_organization_id.map(|id| id.to_string()),
            impersonated_by: s.impersonated_by.map(|id| id.to_string()),
            created_at: s.created_at,
            updated_at: s.updated_at,
        }
    }
}

/// 登录 / 注册成功响应数据对象 [Response DTO]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuthResource {
    /// 明文鉴权会话 Token（仅签发当下返回一次）
    pub token: String,
    pub user: UserResource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionResource>,
}

/// 获取当前会话响应数据对象 [Response DTO]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionContextResource {
    pub session: SessionResource,
    pub user: UserResource,
}

/// 通用操作成功状态响应数据对象 [Response DTO]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StatusResource {
    pub status: bool,
}

impl StatusResource {
    #[must_use]
    pub fn ok() -> Self {
        Self { status: true }
    }
}

/// 统一登录响应（普通登录与 2FA Challenge 共享根结构）
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SignInResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<UserResource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionResource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub two_factor_redirect: Option<bool>,
}

impl From<AuthResource> for SignInResponse {
    fn from(auth: AuthResource) -> Self {
        Self {
            token: Some(auth.token),
            user: Some(auth.user),
            session: auth.session,
            two_factor_redirect: None,
        }
    }
}

impl From<TwoFactorRedirectResource> for SignInResponse {
    fn from(redirect: TwoFactorRedirectResource) -> Self {
        Self {
            token: None,
            user: None,
            session: None,
            two_factor_redirect: Some(redirect.two_factor_redirect),
        }
    }
}

/// 绑定激活 2FA 或验证 2FA 的统一返回（绑定场景无 `token`，不返回空字符串）
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TwoFactorVerifyResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    pub user: UserResource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionResource>,
}

impl From<AuthResource> for TwoFactorVerifyResponse {
    fn from(auth: AuthResource) -> Self {
        Self {
            token: Some(auth.token),
            user: auth.user,
            session: auth.session,
        }
    }
}

/// 首页导航响应资源
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct HomeResource {
    pub app: String,
    pub version: String,
    pub status: String,
    pub docs: String,
}
