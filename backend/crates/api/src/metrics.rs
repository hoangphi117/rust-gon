use std::sync::OnceLock;
use std::time::Instant;

use axum::extract::{MatchedPath, Request};
use axum::middleware::Next;
use axum::response::Response;
use metrics::{counter, histogram};
use metrics_exporter_prometheus::{Matcher, PrometheusBuilder, PrometheusHandle};
use rust_gon_core::service::CacheMetrics;

static PROMETHEUS_HANDLE: OnceLock<PrometheusHandle> = OnceLock::new();

pub fn init_prometheus() -> PrometheusHandle {
    PROMETHEUS_HANDLE
        .get_or_init(|| {
            let latency_buckets = &[0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1, 0.25, 0.5, 1.0];
            PrometheusBuilder::new()
                .set_buckets_for_metric(
                    Matcher::Full("http_request_duration_seconds".to_string()),
                    latency_buckets,
                )
                .expect("valid histogram buckets")
                .install_recorder()
                .expect("failed to install Prometheus recorder")
        })
        .clone()
}

#[derive(Debug, Default)]
pub struct PrometheusCacheMetrics;

impl CacheMetrics for PrometheusCacheMetrics {
    fn record_hit(&self) {
        counter!("cache_requests_total", "result" => "hit").increment(1);
    }

    fn record_miss(&self) {
        counter!("cache_requests_total", "result" => "miss").increment(1);
    }

    fn record_negative_hit(&self) {
        counter!("cache_requests_total", "result" => "negative_hit").increment(1);
    }

    fn record_error(&self) {
        counter!("cache_requests_total", "result" => "error").increment(1);
    }
}

pub fn record_rate_limit_decision(decision: &'static str) {
    counter!("rate_limit_requests_total", "decision" => decision).increment(1);
}

pub fn record_analytics_event_dropped(reason: &'static str) {
    counter!("analytics_events_dropped_total", "reason" => reason).increment(1);
}

pub async fn track_http_metrics(req: Request, next: Next) -> Response {
    let path = req
        .extensions()
        .get::<MatchedPath>()
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| "unmatched".to_string());

    if path == "/metrics" {
        return next.run(req).await;
    }

    let method = req.method().as_str().to_string();
    let start = Instant::now();
    let response = next.run(req).await;
    let elapsed = start.elapsed().as_secs_f64();
    let status = response.status().as_u16().to_string();

    counter!(
        "http_requests_total",
        "method" => method.clone(),
        "path" => path.clone(),
        "status" => status,
    )
    .increment(1);

    histogram!(
        "http_request_duration_seconds",
        "method" => method,
        "path" => path,
    )
    .record(elapsed);

    response
}
