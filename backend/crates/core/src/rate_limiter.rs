use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use thiserror::Error;

pub trait Clock: Send + Sync {
    fn now_millis(&self) -> u64;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_millis(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RateLimitConfig {
    pub refill_per_sec: f64,
    pub burst: u32,
}

impl Default for RateLimitConfig {
    fn default() -> Self {
        Self {
            refill_per_sec: 10.0,
            burst: 20,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateLimitDecision {
    Allowed,
    Denied { retry_after: Duration },
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RateLimitError {
    #[error("rate limiter backend error: {0}")]
    Backend(String),
}

#[async_trait]
pub trait RateLimiter: Send + Sync {
    async fn check(&self, key: &str) -> Result<RateLimitDecision, RateLimitError>;
}

#[derive(Debug, Clone, Copy)]
struct BucketState {
    tokens: f64,
    last_refill_ms: u64,
}

pub struct InMemoryTokenBucket<C: Clock> {
    clock: C,
    config: RateLimitConfig,
    buckets: Mutex<HashMap<String, BucketState>>,
}

impl<C: Clock> InMemoryTokenBucket<C> {
    pub fn new(clock: C, config: RateLimitConfig) -> Self {
        Self {
            clock,
            config,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    pub fn check_sync(&self, key: &str) -> RateLimitDecision {
        let now_ms = self.clock.now_millis();
        let capacity = f64::from(self.config.burst.max(1));
        let refill_per_sec = self.config.refill_per_sec.max(f64::EPSILON);

        let mut buckets = self
            .buckets
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let state = buckets.entry(key.to_string()).or_insert(BucketState {
            tokens: capacity,
            last_refill_ms: now_ms,
        });

        let elapsed_ms = now_ms.saturating_sub(state.last_refill_ms);
        if elapsed_ms > 0 {
            let refilled = (elapsed_ms as f64 / 1000.0) * refill_per_sec;
            state.tokens = (state.tokens + refilled).min(capacity);
            state.last_refill_ms = now_ms;
        }

        if state.tokens >= 1.0 {
            state.tokens -= 1.0;
            RateLimitDecision::Allowed
        } else {
            let deficit = 1.0 - state.tokens;
            let retry_secs = (deficit / refill_per_sec).ceil().max(1.0) as u64;
            RateLimitDecision::Denied {
                retry_after: Duration::from_secs(retry_secs),
            }
        }
    }
}

#[async_trait]
impl<C: Clock> RateLimiter for InMemoryTokenBucket<C> {
    async fn check(&self, key: &str) -> Result<RateLimitDecision, RateLimitError> {
        Ok(self.check_sync(key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    #[derive(Clone)]
    struct FakeClock {
        now_ms: Arc<AtomicU64>,
    }

    impl FakeClock {
        fn new(start_ms: u64) -> Self {
            Self {
                now_ms: Arc::new(AtomicU64::new(start_ms)),
            }
        }

        fn advance(&self, delta: Duration) {
            self.now_ms
                .fetch_add(delta.as_millis() as u64, Ordering::SeqCst);
        }
    }

    impl Clock for FakeClock {
        fn now_millis(&self) -> u64 {
            self.now_ms.load(Ordering::SeqCst)
        }
    }

    #[tokio::test]
    async fn allows_up_to_burst_then_denies_with_retry_after() {
        let clock = FakeClock::new(1_000);
        let limiter = InMemoryTokenBucket::new(
            clock,
            RateLimitConfig {
                refill_per_sec: 2.0,
                burst: 3,
            },
        );

        for _ in 0..3 {
            assert_eq!(
                limiter.check("10.0.0.1").await.unwrap(),
                RateLimitDecision::Allowed
            );
        }

        match limiter.check("10.0.0.1").await.unwrap() {
            RateLimitDecision::Denied { retry_after } => {
                assert!(retry_after >= Duration::from_secs(1));
            }
            RateLimitDecision::Allowed => panic!("expected 4th request to be denied"),
        }
    }

    #[tokio::test]
    async fn refills_tokens_as_fake_clock_advances() {
        let clock = FakeClock::new(1_000);
        let limiter = InMemoryTokenBucket::new(
            clock.clone(),
            RateLimitConfig {
                refill_per_sec: 2.0,
                burst: 2,
            },
        );

        assert_eq!(
            limiter.check("client").await.unwrap(),
            RateLimitDecision::Allowed
        );
        assert_eq!(
            limiter.check("client").await.unwrap(),
            RateLimitDecision::Allowed
        );
        assert!(matches!(
            limiter.check("client").await.unwrap(),
            RateLimitDecision::Denied { .. }
        ));

        // At 2 tokens/sec, 500ms refills 1 full token.
        clock.advance(Duration::from_millis(500));
        assert_eq!(
            limiter.check("client").await.unwrap(),
            RateLimitDecision::Allowed
        );
        assert!(matches!(
            limiter.check("client").await.unwrap(),
            RateLimitDecision::Denied { .. }
        ));
    }

    #[tokio::test]
    async fn caps_refilled_tokens_at_burst_capacity() {
        let clock = FakeClock::new(1_000);
        let limiter = InMemoryTokenBucket::new(
            clock.clone(),
            RateLimitConfig {
                refill_per_sec: 10.0,
                burst: 2,
            },
        );

        assert_eq!(
            limiter.check("client").await.unwrap(),
            RateLimitDecision::Allowed
        );
        clock.advance(Duration::from_secs(60));

        assert_eq!(
            limiter.check("client").await.unwrap(),
            RateLimitDecision::Allowed
        );
        assert_eq!(
            limiter.check("client").await.unwrap(),
            RateLimitDecision::Allowed
        );
        assert!(matches!(
            limiter.check("client").await.unwrap(),
            RateLimitDecision::Denied { .. }
        ));
    }

    #[tokio::test]
    async fn isolates_buckets_per_client_key() {
        let clock = FakeClock::new(1_000);
        let limiter = InMemoryTokenBucket::new(
            clock,
            RateLimitConfig {
                refill_per_sec: 1.0,
                burst: 1,
            },
        );

        assert_eq!(
            limiter.check("ip-a").await.unwrap(),
            RateLimitDecision::Allowed
        );
        assert!(matches!(
            limiter.check("ip-a").await.unwrap(),
            RateLimitDecision::Denied { .. }
        ));
        assert_eq!(
            limiter.check("ip-b").await.unwrap(),
            RateLimitDecision::Allowed
        );
    }
}
