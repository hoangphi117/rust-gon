use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use http_body_util::BodyExt;
use rust_gon_api::metrics::{init_prometheus, PrometheusCacheMetrics};
use rust_gon_api::{build_router, AppState, CreateUrlResponse};
use rust_gon_core::rate_limiter::{
    RateLimitConfig, RateLimitDecision, RateLimitError, RateLimiter,
};
use rust_gon_core::service::{CacheConfig, CachedUrlService};
use rust_gon_infra::postgres::PostgresUrlRepository;
use rust_gon_infra::redis_cache::RedisUrlCache;
use rust_gon_infra::redis_rate_limiter::RedisRateLimiter;
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;
use uuid::Uuid;

async fn setup_app_with_rate_limiter(rate_limiter: Arc<dyn RateLimiter>) -> axum::Router {
    let database_url =
        std::env::var("DATABASE_URL").expect("DATABASE_URL must be set for HTTP integration tests");
    let redis_url =
        std::env::var("REDIS_URL").expect("REDIS_URL must be set for HTTP integration tests");

    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&database_url)
        .await
        .expect("connect postgres");

    let repo = PostgresUrlRepository::new(pool);
    repo.run_migrations().await.expect("run migrations");

    let cache = RedisUrlCache::connect(&redis_url)
        .await
        .expect("connect redis");
    let metrics_handle = init_prometheus();

    let service = CachedUrlService::new(
        Arc::new(repo),
        Arc::new(cache),
        CacheConfig {
            positive_ttl: Duration::from_secs(60),
            negative_ttl: Duration::from_secs(60),
        },
        Arc::new(PrometheusCacheMetrics),
    );

    build_router(AppState {
        service: Arc::new(service),
        rate_limiter,
        public_base_url: "http://localhost:80".into(),
        metrics_handle,
    })
}

async fn setup_app() -> axum::Router {
    let redis_url =
        std::env::var("REDIS_URL").expect("REDIS_URL must be set for HTTP integration tests");
    let limiter = RedisRateLimiter::connect(
        &redis_url,
        RateLimitConfig {
            refill_per_sec: 100.0,
            burst: 100,
        },
    )
    .await
    .expect("connect redis rate limiter");
    setup_app_with_rate_limiter(Arc::new(limiter)).await
}

struct FailingRateLimiter;

#[async_trait]
impl RateLimiter for FailingRateLimiter {
    async fn check(&self, _key: &str) -> Result<RateLimitDecision, RateLimitError> {
        Err(RateLimitError::Backend("redis unavailable".into()))
    }
}

#[tokio::test]
async fn post_urls_and_get_redirect_302() {
    let app = setup_app().await;

    let req = Request::builder()
        .method("POST")
        .uri("/urls")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-real-ip", format!("ip-{}", Uuid::new_v4().simple()))
        .body(Body::from(r#"{"long_url":"https://example.com/hello"}"#))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);

    let body = res.into_body().collect().await.unwrap().to_bytes();
    let created: CreateUrlResponse = serde_json::from_slice(&body).unwrap();
    let code = created
        .short_url
        .strip_prefix("http://localhost:80/")
        .expect("short_url must start with public base url");

    for _ in 0..2 {
        let redirect_req = Request::builder()
            .method("GET")
            .uri(format!("/{code}"))
            .body(Body::empty())
            .unwrap();

        let redirect_res = app.clone().oneshot(redirect_req).await.unwrap();
        assert_eq!(redirect_res.status(), StatusCode::FOUND);
        assert_eq!(
            redirect_res.headers().get(header::LOCATION).unwrap(),
            "https://example.com/hello"
        );
    }
}

#[tokio::test]
async fn post_urls_rejects_ssrf_with_400() {
    let app = setup_app().await;

    let req = Request::builder()
        .method("POST")
        .uri("/urls")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-real-ip", format!("ip-{}", Uuid::new_v4().simple()))
        .body(Body::from(
            r#"{"long_url":"http://169.254.169.254/latest/meta-data/"}"#,
        ))
        .unwrap();

    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn post_urls_duplicate_alias_returns_409() {
    let app = setup_app().await;
    let alias = format!("dup-{}", Uuid::new_v4().simple());
    let payload = format!(r#"{{"long_url":"https://example.com/a","alias":"{alias}"}}"#);
    let ip = format!("ip-{}", Uuid::new_v4().simple());

    let first = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/urls")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-real-ip", &ip)
                .body(Body::from(payload.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::CREATED);

    let second = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/urls")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-real-ip", &ip)
                .body(Body::from(payload))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(second.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn get_unknown_code_returns_404_and_creating_alias_invalidates_negative_cache() {
    let app = setup_app().await;
    let alias = format!("neg-{}", Uuid::new_v4().simple());

    let miss_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/{alias}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(miss_res.status(), StatusCode::NOT_FOUND);

    let payload = format!(r#"{{"long_url":"https://example.com/now-live","alias":"{alias}"}}"#);
    let create_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/urls")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-real-ip", format!("ip-{}", Uuid::new_v4().simple()))
                .body(Body::from(payload))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create_res.status(), StatusCode::CREATED);

    let hit_res = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/{alias}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(hit_res.status(), StatusCode::FOUND);
    assert_eq!(
        hit_res.headers().get(header::LOCATION).unwrap(),
        "https://example.com/now-live"
    );
}

#[tokio::test]
async fn post_urls_returns_429_with_retry_after_and_isolates_clients() {
    let redis_url =
        std::env::var("REDIS_URL").expect("REDIS_URL must be set for HTTP integration tests");
    let limiter = RedisRateLimiter::connect(
        &redis_url,
        RateLimitConfig {
            refill_per_sec: 1.0,
            burst: 2,
        },
    )
    .await
    .expect("connect redis rate limiter");
    let app = setup_app_with_rate_limiter(Arc::new(limiter)).await;

    let ip_a = format!("rl-a-{}", Uuid::new_v4().simple());
    let ip_b = format!("rl-b-{}", Uuid::new_v4().simple());

    for _ in 0..2 {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/urls")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("x-real-ip", &ip_a)
                    .body(Body::from(r#"{"long_url":"https://example.com/rl"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    let denied = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/urls")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-real-ip", &ip_a)
                .body(Body::from(r#"{"long_url":"https://example.com/rl"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::TOO_MANY_REQUESTS);
    let retry_after: u64 = denied
        .headers()
        .get(header::RETRY_AFTER)
        .expect("Retry-After header must be present")
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(retry_after >= 1);

    // Different client IP is unaffected.
    let other_client = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/urls")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-real-ip", &ip_b)
                .body(Body::from(r#"{"long_url":"https://example.com/rl-b"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(other_client.status(), StatusCode::CREATED);

    // GET /{code} is not blocked by the POST /urls bucket.
    let get_res = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/nonexistent-after-429")
                .header("x-real-ip", &ip_a)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(get_res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn post_urls_fails_open_when_rate_limiter_errors() {
    let app = setup_app_with_rate_limiter(Arc::new(FailingRateLimiter)).await;

    let res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/urls")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-real-ip", "198.51.100.1")
                .body(Body::from(
                    r#"{"long_url":"https://example.com/fail-open"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
}

#[tokio::test]
async fn get_metrics_exposes_prometheus_counters_and_histograms() {
    let app = setup_app().await;

    let _ = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    let res = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/metrics")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(res.status(), StatusCode::OK);
    let body =
        String::from_utf8(res.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    assert!(body.contains("http_requests_total"));
    assert!(body.contains("http_request_duration_seconds"));
}
