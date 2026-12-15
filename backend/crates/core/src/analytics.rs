use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClickEvent {
    pub event_id: Uuid,
    pub short_code: String,
    pub clicked_at: DateTime<Utc>,
    pub ip_hash: Option<String>,
    pub user_agent: Option<String>,
    pub referer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClickStats {
    pub short_code: String,
    pub total_clicks: u64,
    pub last_clicked_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PublishError {
    #[error("event publish error: {0}")]
    Backend(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AnalyticsError {
    #[error("analytics storage error: {0}")]
    Backend(String),
}

#[async_trait]
pub trait EventPublisher: Send + Sync {
    async fn publish_click(&self, event: &ClickEvent) -> Result<(), PublishError>;
}

#[async_trait]
pub trait AnalyticsRepository: Send + Sync {
    async fn insert_batch(&self, events: &[ClickEvent]) -> Result<(), AnalyticsError>;

    async fn get_stats(&self, short_code: &str) -> Result<ClickStats, AnalyticsError>;
}

/// Computes a deterministic 64-char lowercase hex SHA-256 hash of `ip` + `salt` to avoid storing raw PII.
pub fn hash_ip(ip: &str, salt: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(ip.as_bytes());
    hasher.update(b":");
    hasher.update(salt.as_bytes());
    hex::encode(hasher.finalize())
}

/// Accumulates items up to `max_batch_size` before signaling a flush.
#[derive(Debug)]
pub struct EventBatcher<T> {
    items: Vec<T>,
    max_batch_size: usize,
}

impl<T> EventBatcher<T> {
    pub fn new(max_batch_size: usize) -> Self {
        let cap = max_batch_size.max(1);
        Self {
            items: Vec::with_capacity(cap),
            max_batch_size: cap,
        }
    }

    pub fn push(&mut self, item: T) -> bool {
        self.items.push(item);
        self.items.len() >= self.max_batch_size
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn drain(&mut self) -> Vec<T> {
        let cap = self.max_batch_size;
        std::mem::replace(&mut self.items, Vec::with_capacity(cap))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_ip_is_deterministic_64_char_lowercase_hex_and_sensitive_to_salt_and_ip() {
        let h1 = hash_ip("203.0.113.10", "salt-a");
        let h2 = hash_ip("203.0.113.10", "salt-a");
        let diff_salt = hash_ip("203.0.113.10", "salt-b");
        let diff_ip = hash_ip("203.0.113.11", "salt-a");

        assert_eq!(h1.len(), 64);
        assert!(h1
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_eq!(h1, h2);
        assert_ne!(h1, diff_salt);
        assert_ne!(h1, diff_ip);
    }

    #[test]
    fn click_event_json_roundtrip_preserves_all_fields() {
        let event = ClickEvent {
            event_id: Uuid::new_v4(),
            short_code: "0000001".into(),
            clicked_at: Utc::now(),
            ip_hash: Some(hash_ip("198.51.100.4", "secret")),
            user_agent: Some("Mozilla/5.0".into()),
            referer: Some("https://news.ycombinator.com/".into()),
        };

        let json = serde_json::to_string(&event).expect("serialize ClickEvent");
        let parsed: ClickEvent = serde_json::from_str(&json).expect("deserialize ClickEvent");
        assert_eq!(parsed, event);
    }

    #[test]
    fn event_batcher_signals_flush_at_capacity_and_resets_on_drain() {
        let mut batcher = EventBatcher::new(3);
        assert!(batcher.is_empty());

        assert!(!batcher.push(1));
        assert!(!batcher.push(2));
        assert!(batcher.push(3));
        assert_eq!(batcher.len(), 3);

        let drained = batcher.drain();
        assert_eq!(drained, vec![1, 2, 3]);
        assert!(batcher.is_empty());
    }
}
