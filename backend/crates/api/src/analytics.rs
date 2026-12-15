use std::sync::Arc;

use rust_gon_core::analytics::{ClickEvent, EventPublisher};
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TrySendError;

use crate::metrics::record_analytics_event_dropped;

#[derive(Clone)]
pub struct AsyncClickPublisher {
    tx: mpsc::Sender<ClickEvent>,
}

impl AsyncClickPublisher {
    pub fn spawn(publisher: Arc<dyn EventPublisher>, capacity: usize) -> Self {
        let (tx, mut rx) = mpsc::channel::<ClickEvent>(capacity.max(1));

        tokio::spawn(async move {
            while let Some(event) = rx.recv().await {
                if let Err(err) = publisher.publish_click(&event).await {
                    tracing::warn!(
                        error = %err,
                        short_code = %event.short_code,
                        event_id = %event.event_id,
                        "failed to publish click event; dropping"
                    );
                    record_analytics_event_dropped("publish_error");
                }
            }
        });

        Self { tx }
    }

    pub fn try_publish(&self, event: ClickEvent) {
        match self.tx.try_send(event) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                tracing::warn!("analytics event queue full; dropping click event");
                record_analytics_event_dropped("queue_full");
            }
            Err(TrySendError::Closed(_)) => {
                tracing::warn!("analytics event channel closed; dropping click event");
                record_analytics_event_dropped("channel_closed");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use async_trait::async_trait;
    use chrono::Utc;
    use rust_gon_core::analytics::{ClickEvent, EventPublisher, PublishError};
    use tokio::sync::Notify;
    use uuid::Uuid;

    use super::AsyncClickPublisher;

    fn sample_event(code: &str) -> ClickEvent {
        ClickEvent {
            event_id: Uuid::new_v4(),
            short_code: code.to_string(),
            clicked_at: Utc::now(),
            ip_hash: Some("a".repeat(64)),
            user_agent: Some("test-agent".into()),
            referer: None,
        }
    }

    struct RecordingPublisher {
        events: Mutex<Vec<ClickEvent>>,
    }

    #[async_trait]
    impl EventPublisher for RecordingPublisher {
        async fn publish_click(&self, event: &ClickEvent) -> Result<(), PublishError> {
            self.events.lock().unwrap().push(event.clone());
            Ok(())
        }
    }

    struct BlockingPublisher {
        started: Notify,
        release: Notify,
        calls: AtomicUsize,
    }

    #[async_trait]
    impl EventPublisher for BlockingPublisher {
        async fn publish_click(&self, _event: &ClickEvent) -> Result<(), PublishError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.started.notify_one();
            self.release.notified().await;
            Ok(())
        }
    }

    struct FailingPublisher {
        calls: AtomicUsize,
    }

    #[async_trait]
    impl EventPublisher for FailingPublisher {
        async fn publish_click(&self, _event: &ClickEvent) -> Result<(), PublishError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Err(PublishError::Backend("rabbitmq down".into()))
        }
    }

    #[tokio::test]
    async fn try_publish_forwards_events_asynchronously() {
        let recorder = Arc::new(RecordingPublisher {
            events: Mutex::new(Vec::new()),
        });
        let publisher = AsyncClickPublisher::spawn(recorder.clone(), 8);

        let event = sample_event("abc1234");
        publisher.try_publish(event.clone());

        for _ in 0..20 {
            if recorder.events.lock().unwrap().len() == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let recorded = recorder.events.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].event_id, event.event_id);
    }

    #[tokio::test]
    async fn try_publish_drops_when_queue_is_full_without_blocking() {
        let blocker = Arc::new(BlockingPublisher {
            started: Notify::new(),
            release: Notify::new(),
            calls: AtomicUsize::new(0),
        });
        let publisher = AsyncClickPublisher::spawn(blocker.clone(), 1);

        // First event is dequeued by worker and blocks inside publish_click.
        publisher.try_publish(sample_event("first"));
        blocker.started.notified().await;

        // Second event fills the capacity-1 channel; third must drop immediately without blocking.
        publisher.try_publish(sample_event("second"));
        publisher.try_publish(sample_event("third"));

        blocker.release.notify_waiters();
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(blocker.calls.load(Ordering::SeqCst) <= 2);
    }

    #[tokio::test]
    async fn background_worker_tolerates_backend_publish_errors() {
        let failing = Arc::new(FailingPublisher {
            calls: AtomicUsize::new(0),
        });
        let publisher = AsyncClickPublisher::spawn(failing.clone(), 4);

        publisher.try_publish(sample_event("err1"));
        publisher.try_publish(sample_event("err2"));

        for _ in 0..20 {
            if failing.calls.load(Ordering::SeqCst) == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        assert_eq!(failing.calls.load(Ordering::SeqCst), 2);
    }
}
