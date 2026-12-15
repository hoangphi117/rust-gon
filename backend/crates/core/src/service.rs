use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};

use crate::cache::{CacheEntry, SingleFlight, UrlCache};
use crate::domain::{RepoError, StorageError, UrlRecord, UrlRepository};

#[derive(Debug, Clone, Copy)]
pub struct CacheConfig {
    pub positive_ttl: Duration,
    pub negative_ttl: Duration,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            positive_ttl: Duration::from_secs(3600),
            negative_ttl: Duration::from_secs(60),
        }
    }
}

pub trait CacheMetrics: Send + Sync {
    fn record_hit(&self);
    fn record_miss(&self);
    fn record_negative_hit(&self);
    fn record_error(&self);
}

#[derive(Debug, Default)]
pub struct NoopCacheMetrics;

impl CacheMetrics for NoopCacheMetrics {
    fn record_hit(&self) {}
    fn record_miss(&self) {}
    fn record_negative_hit(&self) {}
    fn record_error(&self) {}
}

pub struct CachedUrlService {
    repo: Arc<dyn UrlRepository>,
    cache: Arc<dyn UrlCache>,
    single_flight: SingleFlight<Result<Option<UrlRecord>, String>>,
    config: CacheConfig,
    metrics: Arc<dyn CacheMetrics>,
}

impl CachedUrlService {
    pub fn new(
        repo: Arc<dyn UrlRepository>,
        cache: Arc<dyn UrlCache>,
        config: CacheConfig,
        metrics: Arc<dyn CacheMetrics>,
    ) -> Self {
        Self {
            repo,
            cache,
            single_flight: SingleFlight::new(),
            config,
            metrics,
        }
    }

    fn effective_ttl(
        &self,
        expires_at: Option<DateTime<Utc>>,
        now: DateTime<Utc>,
    ) -> Option<Duration> {
        match expires_at {
            None => Some(self.config.positive_ttl),
            Some(exp) => {
                let remaining = exp.signed_duration_since(now).to_std().ok()?;
                if remaining.is_zero() {
                    return None;
                }
                Some(self.config.positive_ttl.min(remaining))
            }
        }
    }

    async fn warm_or_invalidate_cache(&self, record: &UrlRecord, now: DateTime<Utc>) {
        let result = match self.effective_ttl(record.expires_at, now) {
            Some(ttl) => self.cache.set(record, ttl).await,
            None => self.cache.delete(&record.short_code).await,
        };
        if result.is_err() {
            self.metrics.record_error();
        }
    }

    pub async fn resolve_redirect(
        &self,
        code: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<UrlRecord>, StorageError> {
        match self.cache.get(code).await {
            Ok(CacheEntry::Hit(record)) => {
                if record.is_expired(now) {
                    let _ = self.cache.delete(code).await;
                    self.metrics.record_miss();
                    return Ok(None);
                }
                self.metrics.record_hit();
                return Ok(Some(record));
            }
            Ok(CacheEntry::Negative) => {
                self.metrics.record_negative_hit();
                return Ok(None);
            }
            Ok(CacheEntry::Miss) => {
                self.metrics.record_miss();
            }
            Err(_) => {
                self.metrics.record_error();
            }
        }

        let result = self
            .single_flight
            .run(code, || async {
                match self.repo.find_active_by_code(code, now).await {
                    Ok(Some(record)) => {
                        self.warm_or_invalidate_cache(&record, now).await;
                        Ok(Some(record))
                    }
                    Ok(None) => {
                        if self
                            .cache
                            .set_negative(code, self.config.negative_ttl)
                            .await
                            .is_err()
                        {
                            self.metrics.record_error();
                        }
                        Ok(None)
                    }
                    Err(err) => Err(err.to_string()),
                }
            })
            .await;

        result.map_err(StorageError::Backend)
    }

    pub async fn create_with_generated_code(
        &self,
        long_url: &str,
        expires_at: Option<DateTime<Utc>>,
        now: DateTime<Utc>,
    ) -> Result<UrlRecord, RepoError> {
        let record = self
            .repo
            .create_with_generated_code(long_url, expires_at)
            .await?;
        self.warm_or_invalidate_cache(&record, now).await;
        Ok(record)
    }

    pub async fn create_with_alias(
        &self,
        alias: &str,
        long_url: &str,
        expires_at: Option<DateTime<Utc>>,
        now: DateTime<Utc>,
    ) -> Result<UrlRecord, RepoError> {
        let record = self
            .repo
            .create_with_alias(alias, long_url, expires_at)
            .await?;
        self.warm_or_invalidate_cache(&record, now).await;
        Ok(record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::{CacheEntry, CacheError};
    use async_trait::async_trait;
    use chrono::Duration as ChronoDuration;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use tokio::sync::{Barrier, Mutex};

    struct InMemoryRepo {
        records: Mutex<HashMap<String, UrlRecord>>,
        find_calls: AtomicUsize,
        find_delay: Duration,
    }

    impl InMemoryRepo {
        fn new() -> Self {
            Self {
                records: Mutex::new(HashMap::new()),
                find_calls: AtomicUsize::new(0),
                find_delay: Duration::ZERO,
            }
        }

        fn with_delay(delay: Duration) -> Self {
            Self {
                find_delay: delay,
                ..Self::new()
            }
        }

        async fn insert(&self, record: UrlRecord) {
            self.records
                .lock()
                .await
                .insert(record.short_code.clone(), record);
        }

        fn find_count(&self) -> usize {
            self.find_calls.load(Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl UrlRepository for InMemoryRepo {
        async fn create_with_generated_code(
            &self,
            long_url: &str,
            expires_at: Option<DateTime<Utc>>,
        ) -> Result<UrlRecord, RepoError> {
            let record = UrlRecord {
                short_code: "0000001".into(),
                long_url: long_url.into(),
                user_id: None,
                created_at: Utc::now(),
                expires_at,
            };
            self.records
                .lock()
                .await
                .insert(record.short_code.clone(), record.clone());
            Ok(record)
        }

        async fn create_with_alias(
            &self,
            alias: &str,
            long_url: &str,
            expires_at: Option<DateTime<Utc>>,
        ) -> Result<UrlRecord, RepoError> {
            let mut map = self.records.lock().await;
            if map.contains_key(alias) {
                return Err(RepoError::AliasAlreadyExists);
            }
            let record = UrlRecord {
                short_code: alias.into(),
                long_url: long_url.into(),
                user_id: None,
                created_at: Utc::now(),
                expires_at,
            };
            map.insert(alias.into(), record.clone());
            Ok(record)
        }

        async fn find_active_by_code(
            &self,
            code: &str,
            now: DateTime<Utc>,
        ) -> Result<Option<UrlRecord>, StorageError> {
            self.find_calls.fetch_add(1, Ordering::SeqCst);
            if !self.find_delay.is_zero() {
                tokio::time::sleep(self.find_delay).await;
            }
            let map = self.records.lock().await;
            Ok(map.get(code).filter(|r| !r.is_expired(now)).cloned())
        }
    }

    struct InMemoryCache {
        entries: Mutex<HashMap<String, CacheEntry>>,
        fail_all: AtomicBool,
    }

    impl InMemoryCache {
        fn new() -> Self {
            Self {
                entries: Mutex::new(HashMap::new()),
                fail_all: AtomicBool::new(false),
            }
        }

        fn failing() -> Self {
            Self {
                entries: Mutex::new(HashMap::new()),
                fail_all: AtomicBool::new(true),
            }
        }
    }

    #[async_trait]
    impl UrlCache for InMemoryCache {
        async fn get(&self, code: &str) -> Result<CacheEntry, CacheError> {
            if self.fail_all.load(Ordering::SeqCst) {
                return Err(CacheError::Backend("redis down".into()));
            }
            let map = self.entries.lock().await;
            Ok(map.get(code).cloned().unwrap_or(CacheEntry::Miss))
        }

        async fn set(&self, record: &UrlRecord, _ttl: Duration) -> Result<(), CacheError> {
            if self.fail_all.load(Ordering::SeqCst) {
                return Err(CacheError::Backend("redis down".into()));
            }
            self.entries
                .lock()
                .await
                .insert(record.short_code.clone(), CacheEntry::Hit(record.clone()));
            Ok(())
        }

        async fn set_negative(&self, code: &str, _ttl: Duration) -> Result<(), CacheError> {
            if self.fail_all.load(Ordering::SeqCst) {
                return Err(CacheError::Backend("redis down".into()));
            }
            self.entries
                .lock()
                .await
                .insert(code.to_string(), CacheEntry::Negative);
            Ok(())
        }

        async fn delete(&self, code: &str) -> Result<(), CacheError> {
            if self.fail_all.load(Ordering::SeqCst) {
                return Err(CacheError::Backend("redis down".into()));
            }
            self.entries.lock().await.remove(code);
            Ok(())
        }
    }

    fn sample_record(code: &str, expires_at: Option<DateTime<Utc>>) -> UrlRecord {
        UrlRecord {
            short_code: code.into(),
            long_url: format!("https://example.com/{code}"),
            user_id: None,
            created_at: Utc::now() - ChronoDuration::minutes(5),
            expires_at,
        }
    }

    #[tokio::test]
    async fn cache_hit_skips_repository_and_returns_record() {
        let now = Utc::now();
        let repo = Arc::new(InMemoryRepo::new());
        let cache = Arc::new(InMemoryCache::new());
        let record = sample_record("hot1", None);
        cache.set(&record, Duration::from_secs(60)).await.unwrap();

        let service = CachedUrlService::new(
            repo.clone(),
            cache,
            CacheConfig::default(),
            Arc::new(NoopCacheMetrics),
        );

        let found = service.resolve_redirect("hot1", now).await.unwrap();
        assert_eq!(found, Some(record));
        assert_eq!(repo.find_count(), 0);
    }

    #[tokio::test]
    async fn cache_miss_queries_repo_once_and_populates_cache() {
        let now = Utc::now();
        let repo = Arc::new(InMemoryRepo::new());
        let cache = Arc::new(InMemoryCache::new());
        let record = sample_record("miss1", None);
        repo.insert(record.clone()).await;

        let service = CachedUrlService::new(
            repo.clone(),
            cache,
            CacheConfig::default(),
            Arc::new(NoopCacheMetrics),
        );

        assert_eq!(
            service.resolve_redirect("miss1", now).await.unwrap(),
            Some(record.clone())
        );
        assert_eq!(
            service.resolve_redirect("miss1", now).await.unwrap(),
            Some(record)
        );
        assert_eq!(repo.find_count(), 1);
    }

    #[tokio::test]
    async fn cache_miss_on_unknown_code_writes_negative_cache_and_skips_repo_on_second_call() {
        let now = Utc::now();
        let repo = Arc::new(InMemoryRepo::new());
        let cache = Arc::new(InMemoryCache::new());

        let service = CachedUrlService::new(
            repo.clone(),
            cache,
            CacheConfig::default(),
            Arc::new(NoopCacheMetrics),
        );

        assert_eq!(service.resolve_redirect("nope", now).await.unwrap(), None);
        assert_eq!(service.resolve_redirect("nope", now).await.unwrap(), None);
        assert_eq!(repo.find_count(), 1);
    }

    #[tokio::test]
    async fn expired_record_in_cache_returns_none() {
        let now = Utc::now();
        let repo = Arc::new(InMemoryRepo::new());
        let cache = Arc::new(InMemoryCache::new());
        let expired = sample_record("exp1", Some(now - ChronoDuration::seconds(1)));
        cache.set(&expired, Duration::from_secs(60)).await.unwrap();

        let service = CachedUrlService::new(
            repo.clone(),
            cache,
            CacheConfig::default(),
            Arc::new(NoopCacheMetrics),
        );

        assert_eq!(service.resolve_redirect("exp1", now).await.unwrap(), None);
        assert_eq!(repo.find_count(), 0);
    }

    #[tokio::test]
    async fn concurrent_misses_coalesce_via_single_flight() {
        let now = Utc::now();
        let repo = Arc::new(InMemoryRepo::with_delay(Duration::from_millis(30)));
        let cache = Arc::new(InMemoryCache::new());
        let record = sample_record("viral", None);
        repo.insert(record.clone()).await;

        let service = Arc::new(CachedUrlService::new(
            repo.clone(),
            cache,
            CacheConfig::default(),
            Arc::new(NoopCacheMetrics),
        ));
        let barrier = Arc::new(Barrier::new(10));

        let mut handles = Vec::with_capacity(10);
        for _ in 0..10 {
            let service = Arc::clone(&service);
            let barrier = Arc::clone(&barrier);
            handles.push(tokio::spawn(async move {
                barrier.wait().await;
                service.resolve_redirect("viral", now).await
            }));
        }

        for h in handles {
            assert_eq!(h.await.unwrap().unwrap(), Some(record.clone()));
        }
        assert_eq!(repo.find_count(), 1);
    }

    #[tokio::test]
    async fn redis_error_fails_open_to_repository() {
        let now = Utc::now();
        let repo = Arc::new(InMemoryRepo::new());
        let cache = Arc::new(InMemoryCache::failing());
        let record = sample_record("fallback", None);
        repo.insert(record.clone()).await;

        let service = CachedUrlService::new(
            repo.clone(),
            cache,
            CacheConfig::default(),
            Arc::new(NoopCacheMetrics),
        );

        assert_eq!(
            service.resolve_redirect("fallback", now).await.unwrap(),
            Some(record)
        );
        assert_eq!(repo.find_count(), 1);
    }

    #[tokio::test]
    async fn creating_custom_alias_overwrites_negative_cache() {
        let now = Utc::now();
        let repo = Arc::new(InMemoryRepo::new());
        let cache = Arc::new(InMemoryCache::new());

        let service = CachedUrlService::new(
            repo.clone(),
            cache,
            CacheConfig::default(),
            Arc::new(NoopCacheMetrics),
        );

        assert_eq!(
            service.resolve_redirect("custom1", now).await.unwrap(),
            None
        );

        let created = service
            .create_with_alias("custom1", "https://example.com/custom1", None, now)
            .await
            .unwrap();

        let resolved = service.resolve_redirect("custom1", now).await.unwrap();
        assert_eq!(resolved, Some(created));
    }
}
