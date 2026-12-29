//! Rate Limiting 请求速率限制中间件
//!
//! 基于 `tower-governor`，通过可信代理跳数 (`settings.proxy.trusted_hops`)
//! 从 `X-Forwarded-For` 右侧剥离可信代理 IP，防止客户端伪造请求头绕过限流。

use std::net::{IpAddr, Ipv4Addr};

use axum::{
    body::Body,
    http::{HeaderMap, Request},
};
use governor::{clock::QuantaInstant, middleware::NoOpMiddleware};
use loco_rs::app::AppContext;
use tower_governor::{GovernorError, GovernorLayer, governor::GovernorConfigBuilder, key_extractor::KeyExtractor};

use crate::common::config::ProxySettings;

/// 根据 `server.middlewares.remote_ip.enable` 判断是否信任反向代理头
#[must_use]
pub fn trust_proxy_headers(ctx: &AppContext) -> bool {
    ctx.config
        .server
        .middlewares
        .remote_ip
        .as_ref()
        .is_some_and(|m| m.enable)
}

/// 从受信代理请求头解析并校验客户端 IPv4/IPv6 地址。
///
/// 安全规则：
/// - 仅在 `settings.trust_cf_connecting_ip == true` 时读取 `CF-Connecting-IP`；
/// - 否则优先读取 `X-Real-IP`；
/// - 若读取 `X-Forwarded-For`，严格**从右向左**跳过 `trusted_hops.saturating_sub(1)` 个代理追加项，
///   彻底阻止客户端在左侧伪造任意 IP 绕过限流。
#[must_use]
pub fn parse_trusted_proxy_ip(headers: &HeaderMap, settings: &ProxySettings) -> Option<IpAddr> {
    if settings.trust_cf_connecting_ip
        && let Some(ip) = headers
            .get("cf-connecting-ip")
            .and_then(|h| h.to_str().ok())
            .and_then(|val| val.trim().parse::<IpAddr>().ok())
    {
        return Some(ip);
    }

    if let Some(ip) = headers
        .get("x-real-ip")
        .and_then(|h| h.to_str().ok())
        .and_then(|val| val.trim().parse::<IpAddr>().ok())
    {
        return Some(ip);
    }

    let xff = headers.get("x-forwarded-for")?.to_str().ok()?;
    let ips: Vec<IpAddr> = xff.split(',').filter_map(|s| s.trim().parse::<IpAddr>().ok()).collect();
    if ips.is_empty() {
        return None;
    }

    let hops = settings.trusted_hops.max(1);
    let idx = ips.len().saturating_sub(hops);
    ips.get(idx).copied()
}

/// 智能 IP Key 提取器
#[derive(Clone, Debug)]
pub struct SmartIpKeyExtractor {
    pub trust_proxy_headers: bool,
    pub proxy_settings: ProxySettings,
}

impl SmartIpKeyExtractor {
    #[must_use]
    pub fn new(trust_proxy_headers: bool) -> Self {
        Self {
            trust_proxy_headers,
            proxy_settings: ProxySettings::default(),
        }
    }

    #[must_use]
    pub fn with_settings(trust_proxy_headers: bool, proxy_settings: ProxySettings) -> Self {
        Self {
            trust_proxy_headers,
            proxy_settings,
        }
    }
}

impl Default for SmartIpKeyExtractor {
    fn default() -> Self {
        Self::new(false)
    }
}

impl KeyExtractor for SmartIpKeyExtractor {
    type Key = IpAddr;

    fn name(&self) -> &'static str {
        "SmartIpKeyExtractor"
    }

    fn extract<B>(&self, req: &Request<B>) -> Result<Self::Key, GovernorError> {
        if self.trust_proxy_headers
            && let Some(ip) = parse_trusted_proxy_ip(req.headers(), &self.proxy_settings)
        {
            return Ok(ip);
        }

        Ok(tower_governor::key_extractor::PeerIpKeyExtractor
            .extract(req)
            .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST)))
    }
}

/// Rate Limiter Layer 类型别名
pub type AuthRateLimitLayer = GovernorLayer<SmartIpKeyExtractor, NoOpMiddleware<QuantaInstant>, Body>;

fn build_rate_limit_layer(
    trust_proxy: bool,
    proxy_settings: ProxySettings,
    per_second: u64,
    burst_size: u32,
) -> AuthRateLimitLayer {
    assert!(
        per_second > 0 && burst_size > 0,
        "rate limit per_second and burst_size must be positive"
    );
    let config = GovernorConfigBuilder::default()
        .key_extractor(SmartIpKeyExtractor::with_settings(trust_proxy, proxy_settings))
        .per_second(per_second)
        .burst_size(burst_size)
        .finish()
        .expect("positive per_second and burst_size always produce a valid governor config");

    GovernorLayer::new(config)
}

/// 构造用于高风险认证接口 (`/v1/auth/*`) 的 Rate Limiter Layer
#[must_use]
pub fn auth_rate_limit_layer(trust_proxy: bool) -> AuthRateLimitLayer {
    build_rate_limit_layer(trust_proxy, ProxySettings::default(), 2, 10)
}

/// 构造用于常规 API 接口 (`/v1/files`, `/v1/admin`, `/v1/realtime`) 的 Rate Limiter Layer
#[must_use]
pub fn api_rate_limit_layer(trust_proxy: bool) -> AuthRateLimitLayer {
    build_rate_limit_layer(trust_proxy, ProxySettings::default(), 1, 20)
}

/// 构造后台管理员登录专用的 Rate Limiter Layer（更严格突发容忍量：3 次）
#[must_use]
pub fn admin_login_rate_limit_layer(trust_proxy: bool) -> AuthRateLimitLayer {
    build_rate_limit_layer(trust_proxy, ProxySettings::default(), 1, 3)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;

    #[test]
    fn test_smart_ip_key_extractor_ignores_proxy_headers_when_untrusted() {
        let req = Request::builder()
            .header("cf-connecting-ip", "198.51.100.88")
            .header("x-real-ip", "198.51.100.1")
            .header("x-forwarded-for", "203.0.113.195")
            .body(())
            .unwrap();

        let key = SmartIpKeyExtractor::new(false).extract(&req).unwrap();
        assert_eq!(key, IpAddr::V4(Ipv4Addr::LOCALHOST));
    }

    #[test]
    fn test_xff_right_to_left_prevents_spoofing() {
        // 攻击者在最左侧伪造 1.2.3.4，代理在右侧追加真实客户端 203.0.113.195
        let req = Request::builder()
            .header("x-forwarded-for", "1.2.3.4, 203.0.113.195")
            .body(())
            .unwrap();
        let key = SmartIpKeyExtractor::new(true).extract(&req).unwrap();
        assert_eq!(key, IpAddr::V4(Ipv4Addr::new(203, 0, 113, 195)));

        // 两跳可信代理：剥离右侧 2 个条目取出客户端 IP
        let req_2 = Request::builder()
            .header("x-forwarded-for", "1.2.3.4, 198.51.100.77, 10.0.0.1")
            .body(())
            .unwrap();
        let settings = ProxySettings {
            trusted_hops: 2,
            trust_cf_connecting_ip: false,
        };
        let key_2 = SmartIpKeyExtractor::with_settings(true, settings)
            .extract(&req_2)
            .unwrap();
        assert_eq!(key_2, IpAddr::V4(Ipv4Addr::new(198, 51, 100, 77)));
    }

    #[test]
    fn test_cf_connecting_ip_requires_explicit_opt_in() {
        let req = Request::builder()
            .header("cf-connecting-ip", "1.1.1.1")
            .header("x-forwarded-for", "203.0.113.9")
            .body(())
            .unwrap();

        // 默认关闭时不信任 CF-Connecting-IP
        assert_eq!(
            SmartIpKeyExtractor::new(true).extract(&req).unwrap(),
            IpAddr::V4(Ipv4Addr::new(203, 0, 113, 9))
        );

        let settings = ProxySettings {
            trusted_hops: 1,
            trust_cf_connecting_ip: true,
        };
        assert_eq!(
            SmartIpKeyExtractor::with_settings(true, settings)
                .extract(&req)
                .unwrap(),
            IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1))
        );
    }

    #[test]
    fn test_smart_ip_key_extractor_fallback_localhost() {
        let req = Request::builder().body(()).unwrap();
        let key = SmartIpKeyExtractor::new(true).extract(&req).unwrap();
        assert_eq!(key, IpAddr::V4(Ipv4Addr::LOCALHOST));
    }
}
