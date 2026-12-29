use secrecy::SecretString;
use serde::Deserialize;
use utoipa::ToSchema;
use validator::Validate;

use super::validate_password_min_len;

/// 邮箱注册请求参数 [Request DTO]
#[derive(Debug, Clone, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
#[validate(schema(function = "validate_sign_up_req"))]
pub struct SignUpEmailRequest {
    #[validate(email(message = "Invalid email format"), length(max = 255))]
    pub email: String,

    #[schema(value_type = String, format = Password)]
    pub password: SecretString,

    #[validate(length(min = 1, max = 100, message = "Name is required"))]
    pub name: String,

    #[validate(custom(function = "super::validate_http_url"))]
    pub image: Option<String>,
}

/// 邮箱密码登录请求参数 [Request DTO]
#[derive(Debug, Clone, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SignInEmailRequest {
    #[validate(email(message = "Invalid email format"))]
    pub email: String,

    #[schema(value_type = String, format = Password)]
    pub password: SecretString,
}

/// 吊销特定会话请求参数 [Request DTO]
#[derive(Debug, Clone, Default, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RevokeSessionRequest {
    #[validate(length(min = 1))]
    pub token: Option<String>,
    #[serde(alias = "sessionId")]
    #[validate(length(min = 1))]
    pub id: Option<String>,
}

/// 多会话激活切换请求参数 [Request DTO]
#[derive(Debug, Clone, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetActiveSessionRequest {
    #[validate(length(min = 1, message = "sessionToken is required"))]
    pub session_token: String,
}

fn validate_sign_up_req(req: &SignUpEmailRequest) -> Result<(), validator::ValidationError> {
    validate_password_min_len(&req.password)
}
