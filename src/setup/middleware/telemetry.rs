//! # OpenTelemetry HTTP 遥测与指标监控中间件

use std::time::Instant;

use axum::{
    extract::{MatchedPath, Request},
    middleware::Next,
    response::Response,
};
use opentelemetry::{KeyValue, propagation::TextMapPropagator, trace::TraceContextExt};
use opentelemetry_sdk::propagation::TraceContextPropagator;
use tracing::Instrument;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use crate::common::telemetry::{HTTP_METRICS, HeaderExtractor, HeaderInjector};

/// HTTP 遥测与指标跟踪中间件
pub async fn telemetry_middleware(matched_path: Option<MatchedPath>, req: Request, next: Next) -> Response {
    let is_quiet = super::is_quiet_path(req.uri().path());
    let method = req.method().to_string();
    let route = matched_path
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| "not_found".to_string());

    // 静默路径跳过 Span 噪音，但若返回 >= 400（例如 `/readyz` 503）仍记录指标以支撑告警
    if is_quiet {
        let start = Instant::now();
        let response = next.run(req).await;
        let status = response.status().as_u16();
        if status >= 400
            && let Some(metrics) = HTTP_METRICS.get()
        {
            let attrs = [
                KeyValue::new("http.method", method),
                KeyValue::new("http.route", route),
                KeyValue::new("http.status_code", i64::from(status)),
            ];
            metrics.duration.record(start.elapsed().as_secs_f64(), &attrs);
            metrics.total_requests.add(1, &attrs);
        }
        return response;
    }

    let propagator = TraceContextPropagator::new();
    let parent_cx = propagator.extract(&HeaderExtractor(req.headers()));
    let fallback_trace_id = {
        let span_ref = parent_cx.span();
        let sc = span_ref.span_context();
        sc.is_valid().then_some(sc.trace_id())
    };

    let span = tracing::info_span!(
        "HTTP request",
        http.method = %method,
        http.route = %route,
        http.status_code = tracing::field::Empty,
        otel.kind = "SERVER",
    );
    let _ = span.set_parent(parent_cx.clone());

    struct ActiveRequestGuard {
        attrs: [KeyValue; 2],
    }

    impl Drop for ActiveRequestGuard {
        fn drop(&mut self) {
            if let Some(metrics) = HTTP_METRICS.get() {
                metrics.active_requests.add(-1, &self.attrs);
            }
        }
    }

    let _active_guard = HTTP_METRICS.get().map(|metrics| {
        let attrs = [
            KeyValue::new("http.method", method.clone()),
            KeyValue::new("http.route", route.clone()),
        ];
        metrics.active_requests.add(1, &attrs);
        ActiveRequestGuard { attrs }
    });

    let start_time = Instant::now();
    let mut response = next.run(req).instrument(span.clone()).await;
    let elapsed = start_time.elapsed().as_secs_f64();
    let status_code = response.status().as_u16();

    span.record("http.status_code", status_code);

    if let Some(metrics) = HTTP_METRICS.get() {
        let attrs = [
            KeyValue::new("http.method", method),
            KeyValue::new("http.route", route),
            KeyValue::new("http.status_code", i64::from(status_code)),
        ];
        metrics.duration.record(elapsed, &attrs);
        metrics.total_requests.add(1, &attrs);
    }

    let otel_cx = span.context();
    let otel_span_ref = otel_cx.span();
    let otel_sc = otel_span_ref.span_context();

    let trace_id = if otel_sc.is_valid() {
        Some(otel_sc.trace_id())
    } else {
        fallback_trace_id
    };

    if let Some(tid) = trace_id
        && let Ok(val) = axum::http::HeaderValue::from_str(&format!("{tid:032x}"))
    {
        response.headers_mut().insert("x-trace-id", val);
    }

    // 仅在存在真实活动或上游 W3C SpanContext 时注入 `traceparent`，绝不伪造 span_id
    if otel_sc.is_valid() {
        propagator.inject_context(&otel_cx, &mut HeaderInjector(response.headers_mut()));
    } else if parent_cx.span().span_context().is_valid() {
        propagator.inject_context(&parent_cx, &mut HeaderInjector(response.headers_mut()));
    }

    response
}
