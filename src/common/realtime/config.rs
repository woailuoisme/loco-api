//! # Centrifugo 实时通讯配置解析 (Centrifugo Config)

use loco_rs::prelude::*;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};

use crate::common::{config::load_setting_strict, consts::auth::JWT_EXPIRATION_SECS};

/// Centrifugo 实时通讯配置结构体（密钥字段通过 `SecretString` 脱敏，`Debug` 不打印明文）
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct CentrifugoConfig {
    /// Centrifugo HTTP Server API 端点 (例如: `http://localhost:8000/api`)
    pub api_endpoint: String,
    /// Centrifugo HTTP Server API 认证密钥
    #[serde(deserialize_with = "deserialize_secret")]
    pub api_key: SecretString,
    /// Centrifugo 客户端 JWT 签名 HMAC Secret
    #[serde(deserialize_with = "deserialize_secret")]
    pub token_hmac_secret: SecretString,
    /// 客户端 JWT 校验受众 Audience (默认: `centrifugo`)
    pub token_audience: String,
    /// 前端客户端 WebSocket 连接 URL (例如: `ws://localhost:8000/connection/websocket`)
    pub ws_url: String,
    /// Client JWT 默认过期时间 (秒，默认: 86400 即 24 小时)
    pub token_ttl_secs: u64,
    /// HTTP 请求超时时间 (秒，默认: 5)
    pub timeout_sec: u64,
}

fn deserialize_secret<'de, D>(deserializer: D) -> std::result::Result<SecretString, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let s = String::deserialize(deserializer)?;
    Ok(SecretString::from(s))
}

impl Serialize for CentrifugoConfig {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut st = serializer.serialize_struct("CentrifugoConfig", 7)?;
        st.serialize_field("api_endpoint", &self.api_endpoint)?;
        st.serialize_field("api_key", "[REDACTED]")?;
        st.serialize_field("token_hmac_secret", "[REDACTED]")?;
        st.serialize_field("token_audience", &self.token_audience)?;
        st.serialize_field("ws_url", &self.ws_url)?;
        st.serialize_field("token_ttl_secs", &self.token_ttl_secs)?;
        st.serialize_field("timeout_sec", &self.timeout_sec)?;
        st.end()
    }
}

impl Default for CentrifugoConfig {
    fn default() -> Self {
        Self {
            api_endpoint: "http://localhost:8000/api".to_string(),
            api_key: SecretString::from(String::new()),
            token_hmac_secret: SecretString::from(String::new()),
            token_audience: "centrifugo".to_string(),
            ws_url: "ws://localhost:8000/connection/websocket".to_string(),
            token_ttl_secs: JWT_EXPIRATION_SECS as u64,
            timeout_sec: 5,
        }
    }
}

impl CentrifugoConfig {
    /// 从 Loco `AppContext` 的 `settings.centrifugo` 严格解析配置
    pub fn try_from_ctx(ctx: &AppContext) -> std::result::Result<Option<Self>, String> {
        load_setting_strict(ctx, "centrifugo")
    }

    /// 兼容读取方法（解析失败记录 `warn` 并返回 `None`）
    #[must_use]
    pub fn from_ctx(ctx: &AppContext) -> Option<Self> {
        Self::try_from_ctx(ctx)
            .inspect_err(|err| tracing::warn!(error = %err, "Centrifugo 配置解析失败"))
            .ok()
            .flatten()
    }

    /// 检查是否已有效配置实时通讯服务端端点、API Key 与 HMAC 密钥
    #[must_use]
    pub fn is_configured(&self) -> bool {
        !self.api_endpoint.is_empty()
            && !self.api_key.expose_secret().is_empty()
            && !self.token_hmac_secret.expose_secret().is_empty()
    }
}
