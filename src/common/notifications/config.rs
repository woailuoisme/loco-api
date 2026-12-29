//! # 通知渠道配置项解析与提取 (Notification Config)

use loco_rs::prelude::*;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};

use crate::common::{config::load_setting, consts::telegram::REQUEST_TIMEOUT_SECS};

fn deserialize_secret<'de, D>(deserializer: D) -> std::result::Result<SecretString, D::Error>
where
    D: serde::Deserializer<'de>,
{
    String::deserialize(deserializer).map(SecretString::from)
}

/// Telegram Channel 配置结构体（`bot_token` 使用 `SecretString` 脱敏防日志泄露）
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct TelegramConfig {
    /// Telegram Bot API Token
    #[serde(deserialize_with = "deserialize_secret")]
    pub bot_token: SecretString,
    /// 默认 Chat ID (可选，未指定 routing 时回退)
    pub chat_id: Option<String>,
    /// Telegram Bot API 请求基准 URL (默认: `https://api.telegram.org`)
    pub api_url: String,
    /// HTTP 请求超时时间 (秒，默认: `consts::telegram::REQUEST_TIMEOUT_SECS`)
    pub timeout_sec: u64,
}

impl Serialize for TelegramConfig {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut st = serializer.serialize_struct("TelegramConfig", 4)?;
        st.serialize_field("bot_token", "[REDACTED]")?;
        st.serialize_field("chat_id", &self.chat_id)?;
        st.serialize_field("api_url", &self.api_url)?;
        st.serialize_field("timeout_sec", &self.timeout_sec)?;
        st.end()
    }
}

impl Default for TelegramConfig {
    fn default() -> Self {
        Self {
            bot_token: SecretString::from(String::new()),
            chat_id: None,
            api_url: "https://api.telegram.org".to_string(),
            timeout_sec: REQUEST_TIMEOUT_SECS,
        }
    }
}

impl TelegramConfig {
    /// 从 Loco `AppContext` 的 `settings.telegram` 提取配置
    #[must_use]
    pub fn from_ctx(ctx: &AppContext) -> Option<Self> {
        let cfg: Self = load_setting(ctx, "telegram")?;
        (!cfg.bot_token.expose_secret().is_empty()).then_some(cfg)
    }
}
