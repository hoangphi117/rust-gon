use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use http_body_util::BodyExt;
use rust_gon_api::analytics::AsyncClickPublisher;
use rust_gon_api::metrics::{init_prometheus, PrometheusCacheMetrics};
use rust_gon_api::{build_router, AppState, CreateUrlResponse, UrlStatsResponse};
use rust_gon_core::analytics::{
    hash_ip, AnalyticsRepository, ClickEvent, EventPublisher, PublishError,
};
use rust_gon_core::id_obfuscator::IdObfuscator;
use rust_gon_core::rate_limiter::{
    RateLimitConfig, RateLimitDecision, RateLimitError, RateLimiter,
};
use rust_gon_core::service::{CacheConfig, CachedUrlService};
use rust_gon_infra::clickhouse::{ClickHouseAnalyticsRepository, ClickHouseConfig};
use rust_gon_infra::postgres::PostgresUrlRepository;
use rust_gon_infra::redis_cache::RedisUrlCache;
use rust_gon_infra::redis_rate_limiter::RedisRateLimiter;
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;
use uuid::Uuid;

struct CapturingPublisher {
    events: Mutex<Vec<ClickEvent>>,
}

impl CapturingPublisher {
    fn new() -> Self {
        Self {
            events: Mutex::new(Vec::new()),
        }
    }

    fn snapshot(&self) -> Vec<ClickEvent> {
        self.events.lock().unwrap().clone()
    }
}

#[async_trait]
impl EventPublisher for CapturingPublisher {
    async fn publish_click(&self, event: &ClickEvent) -> Result<(), PublishError> {
        self.events.lock().unwrap().push(event.clone());
        Ok(())
    }
}

fn test_clickhouse_config() -> ClickHouseConfig {
    ClickHouseConfig {
        url: std::env::var("CLICKHOUSE_URL")
            .expect("CLICKHOUSE_URL must be set for HTTP integration tests"),
        database: std::env::var("CLICKHOUSE_DB").unwrap_or_else(|_| "rustgon".into()),
        user: std::env::var("CLICKHOUSE_USER").unwrap_or_else(|_| "rustgon".into()),
        password: std::env::var("CLICKHOUSE_PASSWORD").unwrap_or_default(),
    }
}

async fn setup_app_with_deps(
    rate_limiter: Arc<dyn RateLimiter>,
) -> (
    axum::Router,
    Arc<ClickHouseAnalyticsRepository>,
    Arc<CapturingPublisher>,
) {
    let database_url =
        std::env::var("DATABASE_URL").expect("DATABASE_URL must be set for HTTP integration tests");
    let redis_url =
        std::env::var("REDIS_URL").expect("REDIS_URL must be set for HTTP integration tests");

    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&database_url)
        .await
        .expect("connect postgres");

    let obfuscator =
        IdObfuscator::from_secret("test-http-api-short-code-secret").expect("valid test secret");
    let repo = PostgresUrlRepository::new(pool, obfuscator);
    repo.run_migrations().await.expect("run migrations");

    let cache = RedisUrlCache::connect(&redis_url)
        .await
        .expect("connect redis");
    let metrics_handle = init_prometheus();

    let analytics_repo = Arc::new(
        ClickHouseAnalyticsRepository::new(test_clickhouse_config())
            .expect("build clickhouse repo"),
    );
    analytics_repo
        .ensure_schema()
        .await
        .expect("ensure clickhouse schema");

    let captured = Arc::new(CapturingPublisher::new());
    let click_publisher = AsyncClickPublisher::spawn(captured.clone(), 128);

    let service = CachedUrlService::new(
        Arc::new(repo),
        Arc::new(cache),
        CacheConfig {
            positive_ttl: Duration::from_secs(60),
            negative_ttl: Duration::from_secs(60),
        },
        Arc::new(PrometheusCacheMetrics),
    );

    let router = build_router(AppState {
        service: Arc::new(service),
        rate_limiter,
        analytics_repo: analytics_repo.clone(),
        click_publisher,
        analytics_ip_salt: "test-salt".into(),
        public_base_url: "http://localhost:80".into(),
        metrics_handle,
    });

    (router, analytics_repo, captured)
}

async fn setup_app_with_rate_limiter(rate_limiter: Arc<dyn RateLimiter>) -> axum::Router {
    setup_app_with_deps(rate_limiter).await.0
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

#[tokio::test]
async fn get_url_stats_returns_404_for_unknown_code() {
    let app = setup_app().await;
    let unknown = format!("missing-{}", Uuid::new_v4().simple());

    let res = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/urls/{unknown}/stats"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn redirect_publishes_hashed_click_event_and_stats_reflect_clickhouse_count() {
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
    let (app, analytics_repo, captured) = setup_app_with_deps(Arc::new(limiter)).await;

    let alias = format!("st-{}", &Uuid::new_v4().simple().to_string()[..10]);
    let create_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/urls")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-real-ip", format!("ip-{}", Uuid::new_v4().simple()))
                .body(Body::from(format!(
                    r#"{{"long_url":"https://example.com/stats-target","alias":"{alias}"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create_res.status(), StatusCode::CREATED);

    // Before any clicks, stats return 200 with total_clicks == 0 and last_clicked_at == None.
    let initial_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/urls/{alias}/stats"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(initial_res.status(), StatusCode::OK);
    let initial_stats: UrlStatsResponse =
        serde_json::from_slice(&initial_res.into_body().collect().await.unwrap().to_bytes())
            .unwrap();
    assert_eq!(initial_stats.short_code, alias);
    assert_eq!(initial_stats.total_clicks, 0);
    assert!(initial_stats.last_clicked_at.is_none());

    // Trigger redirect with client metadata.
    let redirect_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/{alias}"))
                .header("x-real-ip", "203.0.113.42")
                .header(header::USER_AGENT, "rust-gon-test-ua")
                .header(header::REFERER, "https://ref.example.com/")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(redirect_res.status(), StatusCode::FOUND);

    // Wait briefly for the background publisher task to receive the click event.
    let mut events = captured.snapshot();
    for _ in 0..20 {
        if !events.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        events = captured.snapshot();
    }
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].short_code, alias);
    assert_eq!(
        events[0].ip_hash.as_deref(),
        Some(hash_ip("203.0.113.42", "test-salt").as_str())
    );
    assert_eq!(events[0].user_agent.as_deref(), Some("rust-gon-test-ua"));
    assert_eq!(
        events[0].referer.as_deref(),
        Some("https://ref.example.com/")
    );

    // Simulate worker flushing that event to ClickHouse, then query stats endpoint.
    analytics_repo
        .insert_batch(&events)
        .await
        .expect("insert_batch should succeed");

    let updated_res = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/urls/{alias}/stats"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(updated_res.status(), StatusCode::OK);
    let updated_stats: UrlStatsResponse =
        serde_json::from_slice(&updated_res.into_body().collect().await.unwrap().to_bytes())
            .unwrap();
    assert_eq!(updated_stats.short_code, alias);
    assert_eq!(updated_stats.total_clicks, 1);
    assert!(updated_stats.last_clicked_at.is_some());
}

#[tokio::test]
async fn get_url_qr_returns_svg_and_png_with_cache_and_download_headers() {
    let app = setup_app().await;
    let alias = format!("qr-{}", &Uuid::new_v4().simple().to_string()[..10]);

    let create_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/urls")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-real-ip", format!("ip-{}", Uuid::new_v4().simple()))
                .body(Body::from(format!(
                    r#"{{"long_url":"https://example.com/qr-target","alias":"{alias}"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create_res.status(), StatusCode::CREATED);

    let svg_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/urls/{alias}/qr"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(svg_res.status(), StatusCode::OK);
    assert_eq!(
        svg_res.headers().get(header::CONTENT_TYPE).unwrap(),
        "image/svg+xml"
    );
    assert_eq!(
        svg_res.headers().get(header::CACHE_CONTROL).unwrap(),
        "public, max-age=3600"
    );
    let svg_body = String::from_utf8(
        svg_res
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(svg_body.contains("<svg"));

    let png_res = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!(
                    "/urls/{alias}/qr?format=png&size=320&download=true"
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(png_res.status(), StatusCode::OK);
    assert_eq!(
        png_res.headers().get(header::CONTENT_TYPE).unwrap(),
        "image/png"
    );
    assert_eq!(
        png_res.headers().get(header::CONTENT_DISPOSITION).unwrap(),
        &format!("attachment; filename=\"rust-gon-{alias}.png\"")
    );
    let png_bytes = png_res.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&png_bytes[..8], b"\x89PNG\r\n\x1a\n");
}

#[tokio::test]
async fn get_url_qr_returns_404_for_unknown_code_and_400_for_invalid_params() {
    let app = setup_app().await;
    let missing = format!("no-qr-{}", Uuid::new_v4().simple());

    let not_found = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/urls/{missing}/qr"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(not_found.status(), StatusCode::NOT_FOUND);

    let bad_format = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/urls/{missing}/qr?format=gif"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_format.status(), StatusCode::BAD_REQUEST);

    let bad_size = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/urls/{missing}/qr?size=64"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_size.status(), StatusCode::BAD_REQUEST);
}
