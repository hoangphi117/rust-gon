use std::env;
use std::sync::Arc;
use std::time::Duration;

use rust_gon_infra::clickhouse::{ClickHouseAnalyticsRepository, ClickHouseConfig};
use rust_gon_infra::rabbitmq::{connect_and_declare, start_consumer, RabbitTopology};
use rust_gon_worker::{run_consumer_loop, WorkerConfig};
use tokio::sync::watch;

struct Config {
    rabbitmq_url: String,
    clickhouse: ClickHouseConfig,
    worker: WorkerConfig,
}

impl Config {
    fn from_env() -> Result<Self, String> {
        let rabbitmq_url = env::var("RABBITMQ_URL")
            .map_err(|_| "RABBITMQ_URL environment variable is required".to_string())?;
        let clickhouse_url = env::var("CLICKHOUSE_URL")
            .map_err(|_| "CLICKHOUSE_URL environment variable is required".to_string())?;
        let clickhouse_user = env::var("CLICKHOUSE_USER").unwrap_or_else(|_| "rust_gon".into());
        let clickhouse_password = env::var("CLICKHOUSE_PASSWORD").unwrap_or_default();
        let clickhouse_db =
            env::var("CLICKHOUSE_DB").unwrap_or_else(|_| "rust_gon_analytics".into());

        let batch_size = parse_env_usize("ANALYTICS_BATCH_SIZE", 100)?;
        let flush_interval_ms = parse_env_u64("ANALYTICS_FLUSH_INTERVAL_MS", 1000)?;

        Ok(Self {
            rabbitmq_url,
            clickhouse: ClickHouseConfig {
                url: clickhouse_url,
                database: clickhouse_db,
                user: clickhouse_user,
                password: clickhouse_password,
            },
            worker: WorkerConfig {
                batch_size: batch_size.max(1),
                flush_interval: Duration::from_millis(flush_interval_ms.max(50)),
                retry_backoff: Duration::from_millis(500),
            },
        })
    }
}

fn parse_env_usize(key: &str, default: usize) -> Result<usize, String> {
    match env::var(key) {
        Ok(raw) => raw
            .parse::<usize>()
            .map_err(|err| format!("invalid {key}={raw:?}: {err}")),
        Err(_) => Ok(default),
    }
}

fn parse_env_u64(key: &str, default: u64) -> Result<u64, String> {
    match env::var(key) {
        Ok(raw) => raw
            .parse::<u64>()
            .map_err(|err| format!("invalid {key}={raw:?}: {err}")),
        Err(_) => Ok(default),
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let config = Config::from_env()?;

    let analytics_repo = Arc::new(ClickHouseAnalyticsRepository::new(config.clickhouse)?);
    analytics_repo.ensure_schema().await?;

    let topology = RabbitTopology::default();
    let (_conn, channel) = connect_and_declare(&config.rabbitmq_url, &topology).await?;

    let prefetch = u16::try_from(config.worker.batch_size.saturating_mul(2))
        .unwrap_or(u16::MAX)
        .max(1);
    let consumer = start_consumer(&channel, &topology.queue, "rust-gon-worker", prefetch).await?;

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            let _ = shutdown_tx.send(true);
        }
    });

    tracing::info!(
        batch_size = config.worker.batch_size,
        flush_interval_ms = config.worker.flush_interval.as_millis(),
        queue = %topology.queue,
        "rust-gon-worker started"
    );

    run_consumer_loop(consumer, analytics_repo, config.worker, shutdown_rx).await;
    Ok(())
}
