use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use validator::Validate;

use super::{UserResource, validate_password_min_len};

/// 邮箱 OTP 业务类型白名单
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum EmailOtpType {
    SignIn,
    EmailVerification,
    ForgetPassword,
}

impl EmailOtpType {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SignIn => "sign-in",
            Self::EmailVerification => "email-verification",
            Self::ForgetPassword => "forget-password",
        }
    }
}

impl std::fmt::Display for EmailOtpType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 发送邮箱 OTP 请求参数
#[derive(Debug, Clone, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SendEmailOtpRequest {
    #[validate(email(message = "Invalid email format"), length(max = 255))]
    pub email: String,
    #[serde(rename = "type")]
    pub otp_type: EmailOtpType,
}

/// 检查邮箱 OTP 验证码有效性请求参数
#[derive(Debug, Clone, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CheckEmailOtpRequest {
    #[validate(email(message = "Invalid email format"))]
    pub email: String,
    #[serde(rename = "type")]
    pub otp_type: EmailOtpType,
    #[validate(length(min = 1, max = 16, message = "otp is required"))]
    pub otp: String,
}

/// 邮箱 OTP 登录请求参数
#[derive(Debug, Clone, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SignInEmailOtpRequest {
    #[validate(email(message = "Invalid email format"), length(max = 255))]
    pub email: String,
    #[validate(length(min = 1, max = 16, message = "otp is required"))]
    pub otp: String,
    #[validate(length(min = 1, max = 100))]
    pub name: Option<String>,
    #[validate(custom(function = "super::validate_http_url"))]
    pub image: Option<String>,
}

/// 邮箱验证 OTP 请求参数
#[derive(Debug, Clone, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VerifyEmailOtpRequest {
    #[validate(email(message = "Invalid email format"))]
    pub email: String,
    #[validate(length(min = 1, max = 16, message = "otp is required"))]
    pub otp: String,
}

/// 邮箱 OTP 重置密码请求参数
#[derive(Debug, Clone, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
#[validate(schema(function = "validate_reset_password_req"))]
pub struct ResetPasswordEmailOtpRequest {
    #[validate(email(message = "Invalid email format"))]
    pub email: String,
    #[validate(length(min = 1, max = 16, message = "otp is required"))]
    pub otp: String,
    #[schema(value_type = String, format = Password)]
    pub password: SecretString,
}

fn validate_reset_password_req(req: &ResetPasswordEmailOtpRequest) -> Result<(), validator::ValidationError> {
    validate_password_min_len(&req.password)
}

/// 邮箱 OTP 验证成功响应数据对象
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VerifyEmailOtpResource {
    pub status: bool,
    pub user: UserResource,
}
