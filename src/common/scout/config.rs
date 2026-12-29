//! # Scout / Meilisearch 配置提取器 (Config)

use loco_rs::prelude::*;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};

use crate::common::config::load_setting;

fn deserialize_opt_secret<'de, D>(deserializer: D) -> std::result::Result<Option<SecretString>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(|opt| opt.map(SecretString::from))
}

/// Meilisearch 搜索引擎配置结构体（`api_key` 使用 `SecretString` 脱敏）
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct MeilisearchConfig {
    /// Meilisearch 服务的主机 HTTP 地址 (例如: `http://localhost:7700`)
    pub host: String,
    /// Meilisearch 主密钥 / API Key (Master Key)
    #[serde(alias = "key", default, deserialize_with = "deserialize_opt_secret")]
    pub api_key: Option<SecretString>,
    /// 索引统一前缀 (可选，如 `prod_`, `dev_`)
    #[serde(alias = "prefix")]
    pub index_prefix: Option<String>,
    /// HTTP 请求超时秒数 (默认: 10)
    pub timeout_sec: u64,
}

impl Serialize for MeilisearchConfig {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut st = serializer.serialize_struct("MeilisearchConfig", 4)?;
        st.serialize_field("host", &self.host)?;
        st.serialize_field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))?;
        st.serialize_field("index_prefix", &self.index_prefix)?;
        st.serialize_field("timeout_sec", &self.timeout_sec)?;
        st.end()
    }
}

impl Default for MeilisearchConfig {
    fn default() -> Self {
        Self {
            host: "http://localhost:7700".to_string(),
            api_key: None,
            index_prefix: None,
            timeout_sec: 10,
        }
    }
}

impl MeilisearchConfig {
    /// 从 Loco `AppContext` 的 `settings.scout.meilisearch` 提取配置（解析失败记 `warn`）
    #[must_use]
    pub fn from_ctx(ctx: &AppContext) -> Option<Self> {
        #[derive(Deserialize)]
        struct ScoutHolder {
            meilisearch: Option<MeilisearchConfig>,
        }
        let cfg = load_setting::<ScoutHolder>(ctx, "scout")?.meilisearch?;
        (!cfg.host.trim().is_empty()).then_some(cfg)
    }

    /// 构造带 API Key 的配置便捷方法
    #[must_use]
    pub fn with_api_key(mut self, key: impl Into<String>) -> Self {
        self.api_key = Some(SecretString::from(key.into()));
        self
    }

    /// 读取明文 API Key（仅内部发起认证请求时使用）
    #[must_use]
    pub fn expose_api_key(&self) -> Option<&str> {
        self.api_key
            .as_ref()
            .map(ExposeSecret::expose_secret)
            .filter(|s| !s.is_empty())
    }

    /// 获取附带前缀后的最终 Meilisearch 索引名
    #[must_use]
    pub fn prefixed_index(&self, index_name: &str) -> String {
        self.index_prefix
            .as_deref()
            .map_or_else(|| index_name.to_string(), |prefix| format!("{prefix}{index_name}"))
    }
}
