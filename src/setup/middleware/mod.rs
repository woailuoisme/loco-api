//! # HTTP 中间件注册与管理子模块

pub mod i18n;
pub mod logger;
pub mod rate_limit;
pub mod telemetry;

use loco_rs::{Result, app::AppContext};

use crate::common::config::ProxySettings;

/// 判断是否为静默基础路径（`/favicon.ico` 与系统探针），用于免打访问日志噪音
pub(super) fn is_quiet_path(path: &str) -> bool {
    matches!(
        path,
        "/favicon.ico" | "/livez" | "/readyz" | "/_health" | "/_ping" | "/_readiness"
    )
}

/// 统一注册挂载全局 HTTP 中间件与可选 404 Fallback
pub async fn register(router: axum::Router, ctx: &AppContext) -> Result<axum::Router> {
    let logger_enabled = ctx.config.server.middlewares.logger.as_ref().is_none_or(|m| m.enable);
    let trust_proxy = rate_limit::trust_proxy_headers(ctx);
    let proxy_settings = ProxySettings::from_ctx(ctx);

    let has_static = ctx
        .config
        .server
        .middlewares
        .static_assets
        .as_ref()
        .is_some_and(|s| s.enable);
    let has_spa_fallback = ctx
        .config
        .server
        .middlewares
        .fallback
        .as_ref()
        .is_some_and(|f| f.enable);

    // 仅在未启用静态资源或 SPA fallback 时挂载 API 404 JSON 回退
    let router = if !has_static && !has_spa_fallback {
        router.fallback(logger::not_found_fallback)
    } else {
        router
    };

    let router = router.layer(axum::middleware::from_fn(i18n::i18n_middleware));

    let router = if logger_enabled {
        let proxy_for_log = proxy_settings.clone();
        router.layer(axum::middleware::from_fn(move |req, next| {
            let proxy = proxy_for_log.clone();
            async move { logger::log_request(req, next, trust_proxy, &proxy).await }
        }))
    } else {
        router
    };

    Ok(router.layer(axum::middleware::from_fn(telemetry::telemetry_middleware)))
}
