//! # 通用配置解析、HTTP 客户端与轻量安全原语
//!
//! 收口多模块重复的 `ctx.config.settings` 解析、逗号分隔配置拆分、
//! 超时 `reqwest::Client` 构建与 SHA-256 哈希工具。

use std::time::Duration;

use loco_rs::app::AppContext;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};

/// 从 `ctx.config.settings` 的指定键反序列化强类型配置。
///
/// 键不存在时返回 `None`；键存在但反序列化失败时记录 `tracing::warn!` 后返回 `None`
/// （杜绝静默 `.ok()` 掩盖拼写错误或字段类型不匹配）。
#[must_use]
pub fn load_setting<T: DeserializeOwned>(ctx: &AppContext, key: &str) -> Option<T> {
    let raw = ctx.config.settings.as_ref()?.get(key)?;
    match serde_json::from_value(raw.clone()) {
        Ok(cfg) => Some(cfg),
        Err(err) => {
            tracing::warn!(setting = key, error = %err, "配置段反序列化失败，已忽略");
            None
        }
    }
}

/// 严格加载 `ctx.config.settings` 指定配置段：缺失返回 `Ok(None)`，结构非法返回 `Err`。
pub fn load_setting_strict<T: DeserializeOwned>(ctx: &AppContext, key: &str) -> Result<Option<T>, String> {
    let Some(raw) = ctx.config.settings.as_ref().and_then(|s| s.get(key)) else {
        return Ok(None);
    };
    serde_json::from_value(raw.clone())
        .map(Some)
        .map_err(|err| format!("Invalid settings.{key} configuration: {err}"))
}

/// 展开可能包含逗号分隔多值的 origin 配置项（过滤空白项）
#[must_use]
pub fn split_csv_entries<'a>(values: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    values
        .into_iter()
        .flat_map(|s| s.split(','))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect()
}

/// 构建带统一连接与请求超时的 `reqwest::Client`
pub fn build_http_client(timeout: Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(timeout.min(Duration::from_secs(5)))
        .timeout(timeout)
        .pool_idle_timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| format!("Failed to build HTTP client: {e}"))
}

/// 计算输入文本的 SHA-256 小写十六进制摘要（用于 Session/OTP/Challenge/备用码哈希落库）
#[must_use]
pub fn sha256_hex(input: &str) -> String {
    hex::encode(Sha256::digest(input.as_bytes()))
}

/// 对两个等长或任意长度字符串执行常量时间比较（先哈希定长再逐字节异或）
#[must_use]
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let ha = Sha256::digest(a.as_bytes());
    let hb = Sha256::digest(b.as_bytes());
    let mut diff = 0u8;
    for (x, y) in ha.iter().zip(hb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// 从 `ctx.config.settings.proxy` 解析可信反向代理配置
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(default)]
pub struct ProxySettings {
    /// 可信反向代理跳数（用于 `X-Forwarded-For` 从右向左剥离，默认 1）
    pub trusted_hops: usize,
    /// 仅在确认部署于 Cloudflare 后开启，才信任 `CF-Connecting-IP`
    pub trust_cf_connecting_ip: bool,
}

impl Default for ProxySettings {
    fn default() -> Self {
        Self {
            trusted_hops: 1,
            trust_cf_connecting_ip: false,
        }
    }
}

impl ProxySettings {
    /// 从 `AppContext` 读取代理设置，缺失时采用保守默认值
    #[must_use]
    pub fn from_ctx(ctx: &AppContext) -> Self {
        load_setting(ctx, "proxy").unwrap_or_default()
    }
}

/// 校验 URL 是否为合法的 `http://` 或 `https://` URL
pub fn is_http_url(raw: &str) -> bool {
    url::Url::parse(raw).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_constant_time_eq_and_sha256_hex() {
        assert!(constant_time_eq("abc123", "abc123"));
        assert!(!constant_time_eq("abc123", "abc124"));
        assert_eq!(sha256_hex("hello").len(), 64);
    }

    #[test]
    fn test_split_csv_entries() {
        assert_eq!(
            split_csv_entries(["https://a.com, https://b.com ", "", "https://c.com"]),
            vec!["https://a.com", "https://b.com", "https://c.com"]
        );
    }

    #[test]
    fn test_is_http_url() {
        assert!(is_http_url("https://example.com/a.png"));
        assert!(is_http_url("http://localhost:5150/x"));
        assert!(!is_http_url("javascript:alert(1)"));
        assert!(!is_http_url("data:text/html,hi"));
    }
}
