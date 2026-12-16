use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use http_body_util::BodyExt;
use rust_gon_api::analytics::AsyncClickPublisher;
use rust_gon_api::auth::{
    CreateApiKeyResponse, ListApiKeysResponse, UserResponse, ACCESS_COOKIE_NAME,
    REFRESH_COOKIE_NAME,
};
use rust_gon_api::metrics::{init_prometheus, PrometheusCacheMetrics};
use rust_gon_api::{build_router, AppState, CreateUrlResponse, ListUrlsResponse, UrlStatsResponse};
use rust_gon_core::analytics::{
    hash_ip, AnalyticsRepository, ClickEvent, EventPublisher, PublishError,
};
use rust_gon_core::auth::JwtService;
use rust_gon_core::id_obfuscator::IdObfuscator;
use rust_gon_core::rate_limiter::{
    RateLimitConfig, RateLimitDecision, RateLimitError, RateLimiter,
};
use rust_gon_core::service::{CacheConfig, CachedUrlService};
use rust_gon_infra::clickhouse::{ClickHouseAnalyticsRepository, ClickHouseConfig};
use rust_gon_infra::postgres::PostgresUrlRepository;
use rust_gon_infra::postgres_auth::PostgresAuthRepository;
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
    let auth_repo = Arc::new(PostgresAuthRepository::new(pool.clone()));
    let jwt_service = JwtService::from_secret("test-http-api-jwt-secret-key-at-least-32-chars")
        .expect("valid test jwt secret");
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
        auth_repo,
        jwt_service,
        cookie_secure: false,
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
async fn get_url_stats_requires_auth_and_returns_404_for_unknown_anonymous_or_other_users_code() {
    let app = setup_app().await;
    let unknown = format!("missing-{}", Uuid::new_v4().simple());

    // Unauthenticated -> 401
    let unauth = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/urls/{unknown}/stats"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    let email_a = format!("stats-a-{}@example.com", Uuid::new_v4().simple());
    let email_b = format!("stats-b-{}@example.com", Uuid::new_v4().simple());
    let (access_a, _) = register_test_user(&app, &email_a, "password-stats-a").await;
    let (access_b, _) = register_test_user(&app, &email_b, "password-stats-b").await;

    // Unknown code while authenticated -> 404
    let missing_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/urls/{unknown}/stats"))
                .header(header::COOKIE, format!("{ACCESS_COOKIE_NAME}={access_a}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_res.status(), StatusCode::NOT_FOUND);

    // Anonymous link -> 404 even when authenticated
    let anon_alias = format!("an-{}", &Uuid::new_v4().simple().to_string()[..10]);
    let anon_create = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/urls")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-real-ip", format!("ip-{}", Uuid::new_v4().simple()))
                .body(Body::from(format!(
                    r#"{{"long_url":"https://example.com/anon","alias":"{anon_alias}"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(anon_create.status(), StatusCode::CREATED);

    let anon_stats = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/urls/{anon_alias}/stats"))
                .header(header::COOKIE, format!("{ACCESS_COOKIE_NAME}={access_a}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(anon_stats.status(), StatusCode::NOT_FOUND);

    // User A's link queried by User B -> 404 (IDOR protection)
    let owned_alias = format!("ow-{}", &Uuid::new_v4().simple().to_string()[..10]);
    let owned_create = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/urls")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, format!("{ACCESS_COOKIE_NAME}={access_a}"))
                .header("x-real-ip", format!("ip-{}", Uuid::new_v4().simple()))
                .body(Body::from(format!(
                    r#"{{"long_url":"https://example.com/owned","alias":"{owned_alias}"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(owned_create.status(), StatusCode::CREATED);

    let other_user_stats = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/urls/{owned_alias}/stats"))
                .header(header::COOKIE, format!("{ACCESS_COOKIE_NAME}={access_b}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(other_user_stats.status(), StatusCode::NOT_FOUND);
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
    let owner_email = format!("click-owner-{}@example.com", Uuid::new_v4().simple());
    let (owner_access, _) = register_test_user(&app, &owner_email, "owner-password-123").await;

    let alias = format!("st-{}", &Uuid::new_v4().simple().to_string()[..10]);
    let create_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/urls")
                .header(header::CONTENT_TYPE, "application/json")
                .header(
                    header::COOKIE,
                    format!("{ACCESS_COOKIE_NAME}={owner_access}"),
                )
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
                .header(
                    header::COOKIE,
                    format!("{ACCESS_COOKIE_NAME}={owner_access}"),
                )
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
                .header(
                    header::COOKIE,
                    format!("{ACCESS_COOKIE_NAME}={owner_access}"),
                )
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

fn extract_set_cookie(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    let prefix = format!("{name}=");
    for val in headers.get_all(header::SET_COOKIE) {
        let Ok(raw) = val.to_str() else {
            continue;
        };
        if let Some(rest) = raw.strip_prefix(&prefix) {
            let token = rest.split(';').next().unwrap_or("").to_string();
            return Some(token);
        }
    }
    None
}

async fn register_test_user(app: &axum::Router, email: &str, password: &str) -> (String, String) {
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/register")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-real-ip", format!("ip-{}", Uuid::new_v4().simple()))
                .body(Body::from(
                    serde_json::json!({ "email": email, "password": password }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
    let access = extract_set_cookie(res.headers(), ACCESS_COOKIE_NAME).expect("access cookie");
    let refresh = extract_set_cookie(res.headers(), REFRESH_COOKIE_NAME).expect("refresh cookie");
    assert!(!access.is_empty());
    assert!(!refresh.is_empty());
    (access, refresh)
}

#[tokio::test]
async fn auth_register_me_refresh_rotation_reuse_detection_and_logout() {
    let app = setup_app().await;
    let email = format!("auth-{}@example.com", Uuid::new_v4().simple());
    let password = "correct horse battery staple";

    // Unauthenticated /auth/me -> 401
    let unauth = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/auth/me")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // Register -> 201 with HttpOnly cookies
    let (access1, refresh1) = register_test_user(&app, &email, password).await;

    // Duplicate register -> 409
    let dup = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/register")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-real-ip", format!("ip-{}", Uuid::new_v4().simple()))
                .body(Body::from(
                    serde_json::json!({ "email": email, "password": password }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dup.status(), StatusCode::CONFLICT);

    // Authenticated /auth/me -> 200
    let me_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/auth/me")
                .header(header::COOKIE, format!("{ACCESS_COOKIE_NAME}={access1}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(me_res.status(), StatusCode::OK);
    let me_body = me_res.into_body().collect().await.unwrap().to_bytes();
    let me: UserResponse = serde_json::from_slice(&me_body).unwrap();
    assert_eq!(me.email, email);

    // Refresh rotates token
    let refresh_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/refresh")
                .header(header::COOKIE, format!("{REFRESH_COOKIE_NAME}={refresh1}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(refresh_res.status(), StatusCode::OK);
    let refresh2 = extract_set_cookie(refresh_res.headers(), REFRESH_COOKIE_NAME).unwrap();
    assert_ne!(refresh1, refresh2);

    // Reusing refresh1 triggers reuse detection and revokes refresh2 as well
    let reuse_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/refresh")
                .header(header::COOKIE, format!("{REFRESH_COOKIE_NAME}={refresh1}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(reuse_res.status(), StatusCode::UNAUTHORIZED);

    let after_reuse = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/refresh")
                .header(header::COOKIE, format!("{REFRESH_COOKIE_NAME}={refresh2}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(after_reuse.status(), StatusCode::UNAUTHORIZED);

    // Wrong password login -> 401
    let bad_login = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-real-ip", format!("ip-{}", Uuid::new_v4().simple()))
                .body(Body::from(
                    serde_json::json!({ "email": email, "password": "wrong-password" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_login.status(), StatusCode::UNAUTHORIZED);

    // Valid login -> 200 and logout -> 204
    let login_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-real-ip", format!("ip-{}", Uuid::new_v4().simple()))
                .body(Body::from(
                    serde_json::json!({ "email": email, "password": password }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login_res.status(), StatusCode::OK);
    let refresh3 = extract_set_cookie(login_res.headers(), REFRESH_COOKIE_NAME).unwrap();

    let logout_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/logout")
                .header(header::COOKIE, format!("{REFRESH_COOKIE_NAME}={refresh3}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(logout_res.status(), StatusCode::NO_CONTENT);

    // Logged-out refresh token is revoked
    let post_logout = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/refresh")
                .header(header::COOKIE, format!("{REFRESH_COOKIE_NAME}={refresh3}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(post_logout.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn api_key_lifecycle_and_bearer_auth_for_urls() {
    let app = setup_app().await;
    let email = format!("apikey-{}@example.com", Uuid::new_v4().simple());
    let (access, _) = register_test_user(&app, &email, "super-secret-password").await;

    // Create API key via session cookie
    let create_key_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api-keys")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, format!("{ACCESS_COOKIE_NAME}={access}"))
                .body(Body::from(
                    serde_json::json!({ "name": "Postman" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create_key_res.status(), StatusCode::CREATED);
    let key_bytes = create_key_res
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let created_key: CreateApiKeyResponse = serde_json::from_slice(&key_bytes).unwrap();
    assert!(created_key.api_key.starts_with("rg_"));

    // List API keys
    let list_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api-keys")
                .header(header::COOKIE, format!("{ACCESS_COOKIE_NAME}={access}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list_res.status(), StatusCode::OK);
    let list_bytes = list_res.into_body().collect().await.unwrap().to_bytes();
    let listed: ListApiKeysResponse = serde_json::from_slice(&list_bytes).unwrap();
    assert_eq!(listed.items.len(), 1);
    assert_eq!(listed.items[0].id, created_key.id);

    // Create a short URL using Authorization: Bearer rg_...
    let create_url_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/urls")
                .header(header::CONTENT_TYPE, "application/json")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", created_key.api_key),
                )
                .header("x-real-ip", format!("ip-{}", Uuid::new_v4().simple()))
                .body(Body::from(
                    serde_json::json!({ "long_url": "https://example.com/via-api-key" })
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create_url_res.status(), StatusCode::CREATED);

    // List user URLs using Bearer key
    let urls_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/urls")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", created_key.api_key),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(urls_res.status(), StatusCode::OK);
    let urls_bytes = urls_res.into_body().collect().await.unwrap().to_bytes();
    let urls: ListUrlsResponse = serde_json::from_slice(&urls_bytes).unwrap();
    assert_eq!(urls.items.len(), 1);
    assert_eq!(urls.items[0].long_url, "https://example.com/via-api-key");

    // Revoke API key
    let revoke_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api-keys/{}", created_key.id))
                .header(header::COOKIE, format!("{ACCESS_COOKIE_NAME}={access}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(revoke_res.status(), StatusCode::NO_CONTENT);

    // Revoked API key is immediately rejected
    let rejected = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/urls")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", created_key.api_key),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(rejected.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn user_urls_cursor_pagination_delete_invalidates_cache_and_prevents_idor() {
    let app = setup_app().await;
    let email_a = format!("owner-a-{}@example.com", Uuid::new_v4().simple());
    let email_b = format!("owner-b-{}@example.com", Uuid::new_v4().simple());
    let (access_a, _) = register_test_user(&app, &email_a, "password-owner-a").await;
    let (access_b, _) = register_test_user(&app, &email_b, "password-owner-b").await;

    let mut created_codes = Vec::new();
    for i in 0..3 {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/urls")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::COOKIE, format!("{ACCESS_COOKIE_NAME}={access_a}"))
                    .header("x-real-ip", format!("ip-{}", Uuid::new_v4().simple()))
                    .body(Body::from(
                        serde_json::json!({
                            "long_url": format!("https://example.com/owned-{i}")
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body: CreateUrlResponse = serde_json::from_slice(&bytes).unwrap();
        let code = body.short_url.rsplit('/').next().unwrap().to_string();
        created_codes.push(code);
    }

    // Page 1 (limit=2)
    let page1_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/urls?limit=2")
                .header(header::COOKIE, format!("{ACCESS_COOKIE_NAME}={access_a}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(page1_res.status(), StatusCode::OK);
    let page1_bytes = page1_res.into_body().collect().await.unwrap().to_bytes();
    let page1: ListUrlsResponse = serde_json::from_slice(&page1_bytes).unwrap();
    assert_eq!(page1.items.len(), 2);
    let cursor = page1.next_cursor.expect("expected next_cursor");

    // Page 2
    let page2_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/urls?limit=2&cursor={cursor}"))
                .header(header::COOKIE, format!("{ACCESS_COOKIE_NAME}={access_a}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(page2_res.status(), StatusCode::OK);
    let page2_bytes = page2_res.into_body().collect().await.unwrap().to_bytes();
    let page2: ListUrlsResponse = serde_json::from_slice(&page2_bytes).unwrap();
    assert_eq!(page2.items.len(), 1);
    assert!(page2.next_cursor.is_none());

    // Warm Redis cache for the first created code
    let target_code = &created_codes[0];
    let warm = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/{target_code}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(warm.status(), StatusCode::FOUND);

    // User B cannot delete User A's link (404, no IDOR)
    let idor = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/urls/{target_code}"))
                .header(header::COOKIE, format!("{ACCESS_COOKIE_NAME}={access_b}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(idor.status(), StatusCode::NOT_FOUND);

    // User A deletes their own link -> 204
    let del = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/urls/{target_code}"))
                .header(header::COOKIE, format!("{ACCESS_COOKIE_NAME}={access_a}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(del.status(), StatusCode::NO_CONTENT);

    // Immediately returns 404 (Redis positive cache was invalidated)
    let after_del = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/{target_code}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(after_del.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn change_password_verifies_current_rotates_sessions_and_updates_login() {
    let app = setup_app().await;
    let email = format!("changepw-{}@example.com", Uuid::new_v4().simple());
    let old_pw = "initial-password-123";
    let new_pw = "rotated-password-456";
    let (access, old_refresh) = register_test_user(&app, &email, old_pw).await;

    // Wrong current password -> 401
    let wrong = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/change-password")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, format!("{ACCESS_COOKIE_NAME}={access}"))
                .body(Body::from(
                    serde_json::json!({
                        "current_password": "not-the-right-password",
                        "new_password": new_pw,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

    // Valid change -> 204 and rotates cookies
    let ok = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/change-password")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, format!("{ACCESS_COOKIE_NAME}={access}"))
                .body(Body::from(
                    serde_json::json!({
                        "current_password": old_pw,
                        "new_password": new_pw,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::NO_CONTENT);
    let new_refresh = extract_set_cookie(ok.headers(), REFRESH_COOKIE_NAME).unwrap();
    assert_ne!(new_refresh, old_refresh);

    // Old refresh token was revoked
    let old_refresh_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/refresh")
                .header(
                    header::COOKIE,
                    format!("{REFRESH_COOKIE_NAME}={old_refresh}"),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(old_refresh_res.status(), StatusCode::UNAUTHORIZED);

    // Login with old password fails, login with new password succeeds
    let login_old = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-real-ip", format!("ip-{}", Uuid::new_v4().simple()))
                .body(Body::from(
                    serde_json::json!({ "email": email, "password": old_pw }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login_old.status(), StatusCode::UNAUTHORIZED);

    let login_new = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-real-ip", format!("ip-{}", Uuid::new_v4().simple()))
                .body(Body::from(
                    serde_json::json!({ "email": email, "password": new_pw }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login_new.status(), StatusCode::OK);
}
