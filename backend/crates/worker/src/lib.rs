use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use lapin::message::Delivery;
use lapin::options::{BasicAckOptions, BasicNackOptions};
use lapin::Consumer;
use rust_gon_core::analytics::{AnalyticsRepository, ClickEvent, EventBatcher};
use tokio::sync::watch;
use tokio::time::{interval_at, Instant, MissedTickBehavior};

#[derive(Debug, Clone, Copy)]
pub struct WorkerConfig {
    pub batch_size: usize,
    pub flush_interval: Duration,
    pub retry_backoff: Duration,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            batch_size: 100,
            flush_interval: Duration::from_millis(1000),
            retry_backoff: Duration::from_millis(500),
        }
    }
}

pub async fn run_consumer_loop(
    mut consumer: Consumer,
    analytics_repo: Arc<dyn AnalyticsRepository>,
    config: WorkerConfig,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut batcher = EventBatcher::<(ClickEvent, Delivery)>::new(config.batch_size.max(1));
    let mut ticker = interval_at(
        Instant::now() + config.flush_interval,
        config.flush_interval,
    );
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            delivery_opt = consumer.next() => {
                match delivery_opt {
                    Some(Ok(delivery)) => {
                        match serde_json::from_slice::<ClickEvent>(&delivery.data) {
                            Ok(event) => {
                                if batcher.push((event, delivery)) {
                                    flush_batch(&mut batcher, &analytics_repo, config.retry_backoff).await;
                                }
                            }
                            Err(err) => {
                                tracing::warn!(
                                    error = %err,
                                    "malformed click event payload; routing to DLQ"
                                );
                                if let Err(nack_err) = delivery
                                    .nack(BasicNackOptions {
                                        multiple: false,
                                        requeue: false,
                                    })
                                    .await
                                {
                                    tracing::error!(
                                        error = %nack_err,
                                        "failed to nack malformed delivery"
                                    );
                                }
                            }
                        }
                    }
                    Some(Err(err)) => {
                        tracing::error!(error = %err, "RabbitMQ consumer stream error");
                        break;
                    }
                    None => {
                        tracing::info!("RabbitMQ consumer stream closed");
                        break;
                    }
                }
            }
            _ = ticker.tick() => {
                if !batcher.is_empty() {
                    flush_batch(&mut batcher, &analytics_repo, config.retry_backoff).await;
                }
            }
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    tracing::info!("shutdown signal received; draining pending click batch");
                    break;
                }
            }
        }
    }

    if !batcher.is_empty() {
        flush_batch(&mut batcher, &analytics_repo, config.retry_backoff).await;
    }
}

async fn flush_batch(
    batcher: &mut EventBatcher<(ClickEvent, Delivery)>,
    analytics_repo: &Arc<dyn AnalyticsRepository>,
    retry_backoff: Duration,
) {
    let items = batcher.drain();
    if items.is_empty() {
        return;
    }

    let events: Vec<ClickEvent> = items.iter().map(|(event, _)| event.clone()).collect();
    match analytics_repo.insert_batch(&events).await {
        Ok(()) => {
            for (_, delivery) in items {
                if let Err(err) = delivery.ack(BasicAckOptions::default()).await {
                    tracing::error!(error = %err, "failed to ack click event delivery");
                }
            }
            tracing::debug!(
                batch_size = events.len(),
                "flushed click event batch to ClickHouse"
            );
        }
        Err(err) => {
            tracing::error!(
                error = %err,
                batch_size = events.len(),
                "ClickHouse batch insert failed; requeuing deliveries"
            );
            for (_, delivery) in items {
                if let Err(nack_err) = delivery
                    .nack(BasicNackOptions {
                        multiple: false,
                        requeue: true,
                    })
                    .await
                {
                    tracing::error!(
                        error = %nack_err,
                        "failed to nack delivery for requeue"
                    );
                }
            }
            tokio::time::sleep(retry_backoff).await;
        }
    }
}
