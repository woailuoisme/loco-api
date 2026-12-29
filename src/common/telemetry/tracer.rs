//! # OpenTelemetry 分布式追踪 (Tracer) 初始化模块
//!
//! 负责构建基于 OTLP HTTP 的 `SdkTracerProvider`，并导出当前服务的 Tracer 实例。

use std::time::Duration;

use opentelemetry::trace::TracerProvider;
use opentelemetry_otlp::{SpanExporter, WithExportConfig};
use opentelemetry_sdk::trace::{BatchSpanProcessor, Sampler, SdkTracerProvider, Tracer};

use crate::common::telemetry::{config::OtelConfig, resource};

/// 初始化分布式追踪管线并返回 SdkTracerProvider 与 Tracer
pub fn init_tracer_provider(
    config: &OtelConfig,
) -> Result<(SdkTracerProvider, Tracer), Box<dyn std::error::Error + Send + Sync>> {
    let endpoint = config.signal_endpoint("/v1/traces");
    let exporter = SpanExporter::builder()
        .with_http()
        .with_endpoint(endpoint)
        .with_timeout(Duration::from_secs(config.export_timeout_secs))
        .build()?;

    let ratio = if config.sample_ratio.is_finite() {
        config.sample_ratio
    } else {
        1.0
    };
    let sampler = if ratio >= 1.0 {
        Sampler::AlwaysOn
    } else if ratio <= 0.0 {
        Sampler::AlwaysOff
    } else {
        Sampler::ParentBased(Box::new(Sampler::TraceIdRatioBased(ratio)))
    };

    let resource = resource::build_resource(config);
    let batch_processor = BatchSpanProcessor::builder(exporter).build();

    let tracer_provider = SdkTracerProvider::builder()
        .with_span_processor(batch_processor)
        .with_sampler(sampler)
        .with_resource(resource)
        .build();

    let tracer = tracer_provider.tracer(config.service_name.clone());

    Ok((tracer_provider, tracer))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::telemetry::{logger, meter};

    #[test]
    fn test_otlp_providers_initialize_with_http_client() {
        let cfg = OtelConfig {
            enabled: true,
            ..Default::default()
        };
        let (tracer_provider, _) = init_tracer_provider(&cfg).expect("tracer provider should initialize");
        let meter_provider = meter::init_meter_provider(&cfg).expect("meter provider should initialize");
        let (logger_provider, _) = logger::init_logger_provider(&cfg).expect("logger provider should initialize");
        let _ = tracer_provider.shutdown();
        let _ = meter_provider.shutdown();
        let _ = logger_provider.shutdown();
    }
}
