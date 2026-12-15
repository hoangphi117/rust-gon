use std::env;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use futures_util::StreamExt;
use lapin::options::BasicAckOptions;
use rust_gon_core::analytics::{
    AnalyticsError, AnalyticsRepository, ClickEvent, ClickStats, EventPublisher,
};
use rust_gon_infra::clickhouse::{ClickHouseAnalyticsRepository, ClickHouseConfig};
use rust_gon_infra::rabbitmq::{
    connect_and_declare, start_consumer, RabbitMqEventPublisher, RabbitTopology,
};
use rust_gon_worker::{run_consumer_loop, WorkerConfig};
use tokio::sync::watch;
use tokio::time::timeout;
use uuid::Uuid;

fn test_rabbitmq_url() -> String {
    env::var("RABBITMQ_URL").expect("RABBITMQ_URL must be set for worker integration tests")
}

fn test_clickhouse_config() -> ClickHouseConfig {
    ClickHouseConfig {
        url: env::var("CLICKHOUSE_URL")
            .expect("CLICKHOUSE_URL must be set for worker integration tests"),
        database: env::var("CLICKHOUSE_DB").unwrap_or_else(|_| "rust_gon_analytics".into()),
        user: env::var("CLICKHOUSE_USER").unwrap_or_else(|_| "rust_gon".into()),
        password: env::var("CLICKHOUSE_PASSWORD").unwrap_or_default(),
    }
}

fn unique_topology() -> RabbitTopology {
    let suffix = Uuid::new_v4().simple().to_string();
    RabbitTopology {
        exchange: format!("test.worker.events.{suffix}"),
        queue: format!("test.worker.clicks.{suffix}"),
        routing_key: "click.recorded".to_string(),
        dlx: format!("test.worker.dlx.{suffix}"),
        dlq: format!("test.worker.clicks.dlq.{suffix}"),
    }
}

#[tokio::test]
async fn worker_flushes_by_batch_size_and_timer_and_routes_malformed_to_dlq() {
    let topology = unique_topology();
    let (_conn, channel) = connect_and_declare(&test_rabbitmq_url(), &topology)
        .await
        .expect("RabbitMQ topology should declare");
    let publisher = RabbitMqEventPublisher::from_channel(channel.clone(), topology.clone());

    let clickhouse = Arc::new(
        ClickHouseAnalyticsRepository::new(test_clickhouse_config())
            .expect("ClickHouse client should build"),
    );
    clickhouse
        .ensure_schema()
        .await
        .expect("ClickHouse schema should initialize");

    let short_code = format!("wk{}", &Uuid::new_v4().simple().to_string()[..8]);
    for idx in 0..3 {
        let event = ClickEvent {
            event_id: Uuid::new_v4(),
            short_code: short_code.clone(),
            clicked_at: Utc::now(),
            ip_hash: Some(format!("hash-{idx}")),
            user_agent: Some("worker-test-agent".into()),
            referer: None,
        };
        publisher
            .publish_click(&event)
            .await
            .expect("publish_click should succeed");
    }
    publisher
        .publish_raw(b"{not-valid-json")
        .await
        .expect("publish_raw should succeed");

    let consumer = start_consumer(&channel, &topology.queue, "test-worker-ok", 10)
        .await
        .expect("worker consumer should start");
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let worker_repo: Arc<dyn AnalyticsRepository> = clickhouse.clone();
    let worker_handle = tokio::spawn(run_consumer_loop(
        consumer,
        worker_repo,
        WorkerConfig {
            batch_size: 2,
            flush_interval: Duration::from_millis(150),
            retry_backoff: Duration::from_millis(50),
        },
        shutdown_rx,
    ));

    let mut stats = clickhouse
        .get_stats(&short_code)
        .await
        .expect("get_stats should succeed");
    for _ in 0..20 {
        if stats.total_clicks == 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        stats = clickhouse
            .get_stats(&short_code)
            .await
            .expect("get_stats should succeed");
    }

    let _ = shutdown_tx.send(true);
    timeout(Duration::from_secs(3), worker_handle)
        .await
        .expect("worker should stop cleanly")
        .expect("worker task should not panic");

    assert_eq!(stats.total_clicks, 3);
    assert!(stats.last_clicked_at.is_some());

    let mut dlq_consumer = start_consumer(&channel, &topology.dlq, "test-worker-dlq", 5)
        .await
        .expect("DLQ consumer should start");
    let dlq_delivery = timeout(Duration::from_secs(3), dlq_consumer.next())
        .await
        .expect("malformed payload should arrive in DLQ")
        .expect("DLQ stream should yield item")
        .expect("DLQ delivery should be Ok");
    assert_eq!(dlq_delivery.data, b"{not-valid-json");
    dlq_delivery
        .ack(BasicAckOptions::default())
        .await
        .expect("DLQ ack should succeed");
}

struct FailingAnalyticsRepo {
    attempts: AtomicUsize,
}

#[async_trait]
impl AnalyticsRepository for FailingAnalyticsRepo {
    async fn insert_batch(&self, _events: &[ClickEvent]) -> Result<(), AnalyticsError> {
        self.attempts.fetch_add(1, Ordering::SeqCst);
        Err(AnalyticsError::Backend(
            "simulated clickhouse outage".into(),
        ))
    }

    async fn get_stats(&self, short_code: &str) -> Result<ClickStats, AnalyticsError> {
        Ok(ClickStats {
            short_code: short_code.to_string(),
            total_clicks: 0,
            last_clicked_at: None,
        })
    }
}

#[tokio::test]
async fn worker_requeues_deliveries_when_clickhouse_insert_fails() {
    let topology = unique_topology();
    let (conn, channel) = connect_and_declare(&test_rabbitmq_url(), &topology)
        .await
        .expect("RabbitMQ topology should declare");
    let publisher = RabbitMqEventPublisher::from_channel(channel.clone(), topology.clone());

    let event = ClickEvent {
        event_id: Uuid::new_v4(),
        short_code: "requeue1".to_string(),
        clicked_at: Utc::now(),
        ip_hash: None,
        user_agent: None,
        referer: None,
    };
    publisher
        .publish_click(&event)
        .await
        .expect("publish_click should succeed");

    let failing_repo = Arc::new(FailingAnalyticsRepo {
        attempts: AtomicUsize::new(0),
    });
    let worker_channel = conn
        .create_channel()
        .await
        .expect("worker channel should open");
    let consumer = start_consumer(&worker_channel, &topology.queue, "test-worker-fail", 1)
        .await
        .expect("worker consumer should start");
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let worker_repo: Arc<dyn AnalyticsRepository> = failing_repo.clone();
    let worker_handle = tokio::spawn(run_consumer_loop(
        consumer,
        worker_repo,
        WorkerConfig {
            batch_size: 1,
            flush_interval: Duration::from_millis(100),
            retry_backoff: Duration::from_millis(100),
        },
        shutdown_rx,
    ));

    for _ in 0..20 {
        if failing_repo.attempts.load(Ordering::SeqCst) >= 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let _ = shutdown_tx.send(true);
    timeout(Duration::from_secs(3), worker_handle)
        .await
        .expect("worker should stop cleanly")
        .expect("worker task should not panic");
    worker_channel
        .close(200, "test shutdown")
        .await
        .expect("worker channel should close");

    assert!(failing_repo.attempts.load(Ordering::SeqCst) >= 1);

    let mut verify_consumer = start_consumer(&channel, &topology.queue, "test-worker-verify", 1)
        .await
        .expect("verify consumer should start");
    let requeued = timeout(Duration::from_secs(3), verify_consumer.next())
        .await
        .expect("requeued event should still be present in queue")
        .expect("stream should yield item")
        .expect("delivery should be Ok");
    let decoded: ClickEvent =
        serde_json::from_slice(&requeued.data).expect("requeued payload should decode");
    assert_eq!(decoded.event_id, event.event_id);
    requeued
        .ack(BasicAckOptions::default())
        .await
        .expect("ack should succeed");
}
