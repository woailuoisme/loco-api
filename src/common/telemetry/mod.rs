//! # OpenTelemetry 遥测三位一体核心集成模块
//!
//! 提供基于 OTLP HTTP (端口 4318) 的分布式链路追踪 (Traces)、指标监控 (Metrics) 与日志桥接 (Logs) 统一管理。
//! 遵循 Loco 框架的最佳实践，通过 Hooks 拦截日志管道与优雅停机，同时支持灵活降级回退。

pub mod config;
pub mod logger;
pub mod meter;
pub mod propagator;
pub mod resource;
pub mod tracer;

use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};

use loco_rs::{
    Result,
    app::{AppContext, Hooks},
    logger::Format,
};
use opentelemetry_sdk::{
    logs::SdkLoggerProvider, metrics::SdkMeterProvider, propagation::TraceContextPropagator, trace::SdkTracerProvider,
};
pub use propagator::{HeaderExtractor, HeaderInjector};
use tracing_subscriber::{Layer, layer::SubscriberExt, util::SubscriberInitExt};

pub use config::OtelConfig;
pub use meter::{HTTP_METRICS, HttpMetrics};

static TRACER_PROVIDER: OnceLock<SdkTracerProvider> = OnceLock::new();
static METER_PROVIDER: OnceLock<SdkMeterProvider> = OnceLock::new();
static LOGGER_PROVIDER: OnceLock<SdkLoggerProvider> = OnceLock::new();
static IS_INITIALIZED: AtomicBool = AtomicBool::new(false);

/// 初始化 OpenTelemetry 遥测管线 (Traces, Metrics, Logs)。
///
/// 泛型化 `H: Hooks` 以消除对 `crate::app::App` 的反向依赖。
pub fn init<H: Hooks>(ctx: &AppContext) -> Result<bool> {
    let Some(config) = OtelConfig::from_ctx(ctx) else {
        return Ok(false);
    };
    if !config.enabled {
        return Ok(false);
    }

    opentelemetry::global::set_text_map_propagator(TraceContextPropagator::new());

    // 订阅者尚未初始化，初始化失败时通过 stderr 输出避免告警丢失
    let (tracer_provider, tracer) = match tracer::init_tracer_provider(&config) {
        Ok(res) => res,
        Err(err) => {
            eprintln!("WARN: Failed to initialize OpenTelemetry TracerProvider: {err}");
            return Ok(false);
        }
    };

    let meter_provider = match meter::init_meter_provider(&config) {
        Ok(res) => res,
        Err(err) => {
            eprintln!("WARN: Failed to initialize OpenTelemetry MeterProvider: {err}");
            let _ = tracer_provider.shutdown();
            return Ok(false);
        }
    };

    let (logger_provider, log_bridge) = match logger::init_logger_provider(&config) {
        Ok(res) => res,
        Err(err) => {
            eprintln!("WARN: Failed to initialize OpenTelemetry LoggerProvider: {err}");
            let _ = tracer_provider.shutdown();
            let _ = meter_provider.shutdown();
            return Ok(false);
        }
    };

    let filter =
        loco_rs::logger::init_env_filter::<H>(ctx.config.logger.override_filter.as_ref(), &ctx.config.logger.level);

    let fmt_layer = match ctx.config.logger.format {
        Format::Json => tracing_subscriber::fmt::layer().with_target(true).json().boxed(),
        Format::Pretty => tracing_subscriber::fmt::layer().with_target(true).pretty().boxed(),
        Format::Compact => tracing_subscriber::fmt::layer().with_target(true).compact().boxed(),
    };

    // 阻止 OTel/HTTP exporter 内部日志经 OpenTelemetryTracingBridge 形成自反馈循环
    let bridge_filter = tracing_subscriber::filter::FilterFn::new(|meta| {
        let target = meta.target();
        !target.starts_with("opentelemetry")
            && !target.starts_with("reqwest")
            && !target.starts_with("hyper")
            && !target.starts_with("h2")
    });

    let registry = tracing_subscriber::registry()
        .with(filter)
        .with(fmt_layer)
        .with(tracing_opentelemetry::layer().with_tracer(tracer))
        .with(log_bridge.with_filter(bridge_filter));

    if let Err(err) = registry.try_init() {
        eprintln!("WARN: Tracing subscriber already initialized or failed: {err}");
        let _ = tracer_provider.shutdown();
        let _ = meter_provider.shutdown();
        let _ = logger_provider.shutdown();
        return Ok(false);
    }

    // 仅在订阅者注册成功后绑定全局 Provider 与 HTTP_METRICS
    meter::register_http_metrics(&meter_provider);
    opentelemetry::global::set_tracer_provider(tracer_provider.clone());
    opentelemetry::global::set_meter_provider(meter_provider.clone());

    let _ = TRACER_PROVIDER.set(tracer_provider);
    let _ = METER_PROVIDER.set(meter_provider);
    let _ = LOGGER_PROVIDER.set(logger_provider);

    IS_INITIALIZED.store(true, Ordering::Release);
    tracing::info!(
        service.name = %config.service_name,
        endpoint = %config.endpoint,
        "OpenTelemetry telemetry trinity (Traces, Metrics, Logs) successfully initialized"
    );

    Ok(true)
}

/// 优雅停机并冲刷所有遥测缓冲数据
pub fn shutdown() {
    if !IS_INITIALIZED.load(Ordering::Acquire) {
        return;
    }
    if let Some(tp) = TRACER_PROVIDER.get() {
        let _ = tp.shutdown();
    }
    if let Some(mp) = METER_PROVIDER.get() {
        let _ = mp.shutdown();
    }
    if let Some(lp) = LOGGER_PROVIDER.get() {
        let _ = lp.shutdown();
    }
    IS_INITIALIZED.store(false, Ordering::Release);
}
