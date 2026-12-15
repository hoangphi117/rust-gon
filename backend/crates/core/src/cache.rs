use std::collections::HashMap;
use std::future::Future;
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use thiserror::Error;
use tokio::sync::watch;

use crate::domain::UrlRecord;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheEntry {
    Hit(UrlRecord),
    Negative,
    Miss,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CacheError {
    #[error("cache backend error: {0}")]
    Backend(String),
}

#[async_trait]
pub trait UrlCache: Send + Sync {
    async fn get(&self, code: &str) -> Result<CacheEntry, CacheError>;

    async fn set(&self, record: &UrlRecord, ttl: Duration) -> Result<(), CacheError>;

    async fn set_negative(&self, code: &str, ttl: Duration) -> Result<(), CacheError>;

    async fn delete(&self, code: &str) -> Result<(), CacheError>;
}

struct InFlightGuard<'a, T> {
    in_flight: &'a Mutex<HashMap<String, watch::Receiver<Option<T>>>>,
    key: String,
}

impl<T> Drop for InFlightGuard<'_, T> {
    fn drop(&mut self) {
        if let Ok(mut map) = self.in_flight.lock() {
            map.remove(&self.key);
        }
    }
}

/// Coalesces concurrent lookups for the same key so only one caller executes the loader.
pub struct SingleFlight<T> {
    in_flight: Mutex<HashMap<String, watch::Receiver<Option<T>>>>,
}

impl<T> Default for SingleFlight<T> {
    fn default() -> Self {
        Self::new()
    }
}

enum FlightRole<T> {
    Leader(watch::Sender<Option<T>>),
    Follower(watch::Receiver<Option<T>>),
}

impl<T> SingleFlight<T> {
    pub fn new() -> Self {
        Self {
            in_flight: Mutex::new(HashMap::new()),
        }
    }

    fn acquire_role(&self, key: &str) -> FlightRole<T> {
        let mut map = self
            .in_flight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(rx) = map.get(key) {
            FlightRole::Follower(rx.clone())
        } else {
            let (tx, rx) = watch::channel(None);
            map.insert(key.to_string(), rx);
            FlightRole::Leader(tx)
        }
    }

    pub async fn run<F, Fut>(&self, key: &str, loader: F) -> T
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
        T: Clone,
    {
        match self.acquire_role(key) {
            FlightRole::Leader(tx) => {
                // Ensures the key is removed even if this future is cancelled mid-flight.
                let guard = InFlightGuard {
                    in_flight: &self.in_flight,
                    key: key.to_string(),
                };

                let value = loader().await;
                drop(guard);
                let _ = tx.send(Some(value.clone()));
                value
            }
            FlightRole::Follower(mut rx) => {
                loop {
                    if let Some(val) = rx.borrow().clone() {
                        return val;
                    }
                    if rx.changed().await.is_err() {
                        // Leader was dropped without producing a value; fall back to running loader.
                        break;
                    }
                }
                loader().await
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::sync::{Barrier, Notify};

    #[tokio::test]
    async fn coalesces_concurrent_calls_for_same_key() {
        let sf = Arc::new(SingleFlight::<Result<String, String>>::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(Barrier::new(10));

        let mut handles = Vec::with_capacity(10);
        for _ in 0..10 {
            let sf = Arc::clone(&sf);
            let calls = Arc::clone(&calls);
            let barrier = Arc::clone(&barrier);
            handles.push(tokio::spawn(async move {
                barrier.wait().await;
                sf.run("hot-key", || {
                    let calls = Arc::clone(&calls);
                    async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        Ok("https://example.com/hot".to_string())
                    }
                })
                .await
            }));
        }

        for handle in handles {
            let res = handle.await.expect("task should complete");
            assert_eq!(res, Ok("https://example.com/hot".to_string()));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn different_keys_execute_concurrently_without_blocking_each_other() {
        let sf = Arc::new(SingleFlight::<String>::new());
        let key_barrier = Arc::new(Barrier::new(2));

        let sf1 = Arc::clone(&sf);
        let b1 = Arc::clone(&key_barrier);
        let h1 = tokio::spawn(async move {
            sf1.run("key-a", || async move {
                b1.wait().await;
                "a".to_string()
            })
            .await
        });

        let sf2 = Arc::clone(&sf);
        let b2 = Arc::clone(&key_barrier);
        let h2 = tokio::spawn(async move {
            sf2.run("key-b", || async move {
                b2.wait().await;
                "b".to_string()
            })
            .await
        });

        let (r1, r2) = tokio::time::timeout(Duration::from_secs(1), async {
            (h1.await.unwrap(), h2.await.unwrap())
        })
        .await
        .expect("different keys must not block each other");

        assert_eq!(r1, "a");
        assert_eq!(r2, "b");
    }

    #[tokio::test]
    async fn clears_key_after_error_so_subsequent_calls_retry() {
        let sf = Arc::new(SingleFlight::<Result<String, String>>::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(Barrier::new(4));

        let mut handles = Vec::with_capacity(4);
        for _ in 0..4 {
            let sf = Arc::clone(&sf);
            let calls = Arc::clone(&calls);
            let barrier = Arc::clone(&barrier);
            handles.push(tokio::spawn(async move {
                barrier.wait().await;
                sf.run("flaky", || {
                    let calls = Arc::clone(&calls);
                    async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(20)).await;
                        Err("db timeout".to_string())
                    }
                })
                .await
            }));
        }

        for handle in handles {
            assert_eq!(handle.await.unwrap(), Err("db timeout".to_string()));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let retry = sf
            .run("flaky", || {
                let calls = Arc::clone(&calls);
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok("recovered".to_string())
                }
            })
            .await;

        assert_eq!(retry, Ok("recovered".to_string()));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn removes_key_when_leader_future_is_cancelled() {
        let sf = Arc::new(SingleFlight::<String>::new());
        let started = Arc::new(Notify::new());

        let sf_leader = Arc::clone(&sf);
        let started_leader = Arc::clone(&started);
        let leader = tokio::spawn(async move {
            sf_leader
                .run("cancel-key", || async move {
                    started_leader.notify_one();
                    std::future::pending::<String>().await
                })
                .await
        });

        started.notified().await;
        leader.abort();
        let _ = leader.await;

        let next = tokio::time::timeout(
            Duration::from_secs(1),
            sf.run("cancel-key", || async { "fresh".to_string() }),
        )
        .await
        .expect("cancelled leader must not leave a stale key");

        assert_eq!(next, "fresh");
    }
}
