use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use rust_gon_api::analytics::AsyncClickPublisher;
use rust_gon_api::metrics::{init_prometheus, PrometheusCacheMetrics};
use rust_gon_api::{build_router, AppState};
use rust_gon_core::auth::JwtService;
use rust_gon_core::id_obfuscator::IdObfuscator;
use rust_gon_core::rate_limiter::RateLimitConfig;
use rust_gon_core::service::{CacheConfig, CachedUrlService};
use rust_gon_infra::clickhouse::{ClickHouseAnalyticsRepository, ClickHouseConfig};
use rust_gon_infra::postgres::PostgresUrlRepository;
use rust_gon_infra::postgres_auth::PostgresAuthRepository;
use rust_gon_infra::rabbitmq::{RabbitMqEventPublisher, RabbitTopology};
use rust_gon_infra::redis_cache::RedisUrlCache;
use rust_gon_infra::redis_rate_limiter::RedisRateLimiter;
use sqlx::postgres::PgPoolOptions;
use tokio::net::TcpListener;

struct Config {
    database_url: String,
    redis_url: String,
    rabbitmq_url: String,
    clickhouse: ClickHouseConfig,
    analytics_ip_salt: String,
    analytics_queue_capacity: usize,
    id_obfuscator: IdObfuscator,
    jwt_service: JwtService,
    cookie_secure: bool,
    public_base_url: String,
    bind_addr: String,
    db_max_connections: u32,
    cache_ttl_secs: u64,
    negative_cache_ttl_secs: u64,
    rate_limit_rps: f64,
    rate_limit_burst: u32,
}

impl Config {
    fn from_env() -> Result<Self, String> {
        let database_url = std::env::var("DATABASE_URL")
            .map_err(|_| "DATABASE_URL must be set in environment".to_string())?;
        let redis_url = std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://redis:6379".into());
        let rabbitmq_url = std::env::var("RABBITMQ_URL")
            .map_err(|_| "RABBITMQ_URL must be set in environment".to_string())?;
        let clickhouse_url =
            std::env::var("CLICKHOUSE_URL").unwrap_or_else(|_| "http://clickhouse:8123".into());
        let clickhouse_user = std::env::var("CLICKHOUSE_USER").unwrap_or_else(|_| "rustgon".into());
        let clickhouse_password = std::env::var("CLICKHOUSE_PASSWORD").unwrap_or_default();
        let clickhouse_db = std::env::var("CLICKHOUSE_DB").unwrap_or_else(|_| "rustgon".into());
        let analytics_ip_salt =
            std::env::var("ANALYTICS_IP_SALT").unwrap_or_else(|_| "rustgon-default-salt".into());
        let analytics_queue_capacity = parse_positive_env("ANALYTICS_QUEUE_CAPACITY", 10_000usize);
        let short_code_secret = std::env::var("SHORT_CODE_SECRET")
            .map_err(|_| "SHORT_CODE_SECRET must be set in environment".to_string())?;
        let id_obfuscator =
            IdObfuscator::from_secret(&short_code_secret).map_err(|e| e.to_string())?;
        let jwt_secret = std::env::var("JWT_SECRET")
            .map_err(|_| "JWT_SECRET must be set in environment".to_string())?;
        let jwt_service = JwtService::from_secret(&jwt_secret).map_err(|e| e.to_string())?;
        let cookie_secure = std::env::var("COOKIE_SECURE")
            .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
            .unwrap_or(false);
        let public_base_url =
            std::env::var("PUBLIC_BASE_URL").unwrap_or_else(|_| "http://localhost:8080".into());
        let bind_addr = std::env::var("BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".into());
        let db_max_connections = parse_positive_env("DB_MAX_CONNECTIONS", 10u32);
        let cache_ttl_secs = parse_positive_env("CACHE_TTL_SECS", 3600u64);
        let negative_cache_ttl_secs = parse_positive_env("NEGATIVE_CACHE_TTL_SECS", 60u64);
        let rate_limit_rps = parse_positive_env("RATE_LIMIT_RPS", 10.0f64);
        let rate_limit_burst = parse_positive_env("RATE_LIMIT_BURST", 20u32);

        Ok(Self {
            database_url,
            redis_url,
            rabbitmq_url,
            clickhouse: ClickHouseConfig {
                url: clickhouse_url,
                database: clickhouse_db,
                user: clickhouse_user,
                password: clickhouse_password,
            },
            analytics_ip_salt,
            analytics_queue_capacity,
            id_obfuscator,
            jwt_service,
            cookie_secure,
            public_base_url,
            bind_addr,
            db_max_connections,
            cache_ttl_secs,
            negative_cache_ttl_secs,
            rate_limit_rps,
            rate_limit_burst,
        })
    }
}

fn parse_positive_env<T>(key: &str, default: T) -> T
where
    T: std::str::FromStr + PartialOrd + From<u8>,
{
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse::<T>().ok())
        .filter(|v| *v > T::from(0))
        .unwrap_or(default)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let config = Config::from_env()?;

    let pool = PgPoolOptions::new()
        .max_connections(config.db_max_connections)
        .connect(&config.database_url)
        .await?;

    let auth_repo = Arc::new(PostgresAuthRepository::new(pool.clone()));
    let repo = PostgresUrlRepository::new(pool, config.id_obfuscator);
    repo.run_migrations().await?;

    if std::env::args().any(|arg| arg == "--migrate-only") {
        tracing::info!("migrations completed");
        return Ok(());
    }

    let cache = RedisUrlCache::connect(&config.redis_url).await?;
    let rate_limiter = RedisRateLimiter::connect(
        &config.redis_url,
        RateLimitConfig {
            refill_per_sec: config.rate_limit_rps,
            burst: config.rate_limit_burst,
        },
    )
    .await?;
    let metrics_handle = init_prometheus();
    let cache_config = CacheConfig {
        positive_ttl: Duration::from_secs(config.cache_ttl_secs),
        negative_ttl: Duration::from_secs(config.negative_cache_ttl_secs),
    };

    let analytics_repo = Arc::new(ClickHouseAnalyticsRepository::new(config.clickhouse)?);
    analytics_repo.ensure_schema().await?;

    let rabbit_publisher =
        RabbitMqEventPublisher::connect(&config.rabbitmq_url, RabbitTopology::default()).await?;
    let click_publisher =
        AsyncClickPublisher::spawn(Arc::new(rabbit_publisher), config.analytics_queue_capacity);

    let service = CachedUrlService::new(
        Arc::new(repo),
        Arc::new(cache),
        cache_config,
        Arc::new(PrometheusCacheMetrics),
    );

    let state = AppState {
        service: Arc::new(service),
        auth_repo,
        jwt_service: config.jwt_service,
        cookie_secure: config.cookie_secure,
        rate_limiter: Arc::new(rate_limiter),
        analytics_repo,
        click_publisher,
        analytics_ip_salt: config.analytics_ip_salt,
        public_base_url: config.public_base_url,
        metrics_handle,
    };

    let app = build_router(state);
    let listener = TcpListener::bind(&config.bind_addr).await?;
    tracing::info!(addr = %config.bind_addr, "rust-gon-api listening");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;

    Ok(())
}
