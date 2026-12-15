use std::sync::Arc;

use rust_gon_api::{build_router, AppState};
use rust_gon_infra::postgres::PostgresUrlRepository;
use sqlx::postgres::PgPoolOptions;
use tokio::net::TcpListener;

struct Config {
    database_url: String,
    public_base_url: String,
    bind_addr: String,
    db_max_connections: u32,
}

impl Config {
    fn from_env() -> Result<Self, String> {
        let database_url = std::env::var("DATABASE_URL")
            .map_err(|_| "DATABASE_URL phải được khai báo trong môi trường".to_string())?;
        let public_base_url =
            std::env::var("PUBLIC_BASE_URL").unwrap_or_else(|_| "http://localhost:8080".into());
        let bind_addr = std::env::var("BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".into());
        let db_max_connections = std::env::var("DB_MAX_CONNECTIONS")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .filter(|&n| n > 0)
            .unwrap_or(10);

        Ok(Self {
            database_url,
            public_base_url,
            bind_addr,
            db_max_connections,
        })
    }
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

    let repo = PostgresUrlRepository::new(pool);
    repo.run_migrations().await?;

    if std::env::args().any(|arg| arg == "--migrate-only") {
        tracing::info!("migrations completed");
        return Ok(());
    }

    let state = AppState {
        repo: Arc::new(repo),
        public_base_url: config.public_base_url,
    };

    let app = build_router(state);
    let listener = TcpListener::bind(&config.bind_addr).await?;
    tracing::info!(addr = %config.bind_addr, "rust-gon-api listening");
    axum::serve(listener, app).await?;

    Ok(())
}
