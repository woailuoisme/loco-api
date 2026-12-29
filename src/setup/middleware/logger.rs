//! # HTTP 日志中间件
//!
//! 提供统一 404 Fallback 与结构化请求日志（不记录 Query 参数防 OAuth `code`/`state` 泄露）。

use axum::response::IntoResponse;

use crate::{common::config::ProxySettings, errors::AppError};

/// 全局未匹配路由 (404 Not Found) Fallback 处理器
pub async fn not_found_fallback() -> axum::response::Response {
    AppError::not_found("Route not found").into_response()
}

/// 全局 HTTP 请求日志处理中间件
pub async fn log_request(
    req: axum::extract::Request,
    next: axum::middleware::Next,
    trust_proxy: bool,
    proxy_settings: &ProxySettings,
) -> axum::response::Response {
    let raw_path = req.uri().path();
    let is_quiet = super::is_quiet_path(raw_path);
    let method = req.method().clone();
    let version = req.version();

    // 静默路径正常情况下零字符串分配；常规路径仅记录 `uri.path()`，绝不打印含敏感信息的 query 参数
    let meta = if is_quiet {
        None
    } else {
        let path = raw_path.to_string();
        let client_ip = if trust_proxy {
            super::rate_limit::parse_trusted_proxy_ip(req.headers(), proxy_settings)
                .map_or_else(|| "unknown".to_string(), |ip| ip.to_string())
        } else {
            req.extensions()
                .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
                .map_or_else(|| "unknown".to_string(), |ci| ci.0.ip().to_string())
        };
        Some((path, client_ip))
    };

    let start = std::time::Instant::now();
    let response = next.run(req).await;
    let duration = start.elapsed();
    let status = response.status().as_u16();

    if is_quiet && status < 400 {
        return response;
    }

    let (path, client_ip) = meta.unwrap_or_else(|| ("<quiet-path>".to_string(), "unknown".to_string()));
    let latency_ms = (duration.as_secs_f64() * 100_000.0).round() / 100.0;

    tracing::info!(
        target: "app",
        version = ?version,
        method = %method,
        path = %path,
        status = status,
        latency_ms = latency_ms,
        client_ip = %client_ip,
        "HTTP request"
    );

    response
}
