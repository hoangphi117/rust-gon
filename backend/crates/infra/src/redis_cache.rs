use std::time::Duration;

use async_trait::async_trait;
use redis::aio::ConnectionManager;
use redis::AsyncCommands;
use rust_gon_core::cache::{CacheEntry, CacheError, UrlCache};
use rust_gon_core::domain::UrlRecord;
use serde::{Deserialize, Serialize};

const DEFAULT_KEY_PREFIX: &str = "url:";

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data")]
enum CachedPayload {
    Hit(UrlRecord),
    Negative,
}

#[derive(Clone)]
pub struct RedisUrlCache {
    manager: ConnectionManager,
    key_prefix: String,
}

impl RedisUrlCache {
    pub async fn connect(redis_url: &str) -> Result<Self, CacheError> {
        let client =
            redis::Client::open(redis_url).map_err(|err| CacheError::Backend(err.to_string()))?;
        let manager = ConnectionManager::new(client)
            .await
            .map_err(|err| CacheError::Backend(err.to_string()))?;

        Ok(Self {
            manager,
            key_prefix: DEFAULT_KEY_PREFIX.to_string(),
        })
    }

    fn cache_key(&self, code: &str) -> String {
        format!("{}{}", self.key_prefix, code)
    }

    async fn set_payload(
        &self,
        code: &str,
        payload: &CachedPayload,
        ttl: Duration,
    ) -> Result<(), CacheError> {
        let ttl_secs = ttl.as_secs().max(1);
        let serialized =
            serde_json::to_string(payload).map_err(|err| CacheError::Backend(err.to_string()))?;
        let mut conn = self.manager.clone();
        conn.set_ex::<_, _, ()>(self.cache_key(code), serialized, ttl_secs)
            .await
            .map_err(|err| CacheError::Backend(err.to_string()))
    }
}

#[async_trait]
impl UrlCache for RedisUrlCache {
    async fn get(&self, code: &str) -> Result<CacheEntry, CacheError> {
        let mut conn = self.manager.clone();
        let raw: Option<String> = conn
            .get(self.cache_key(code))
            .await
            .map_err(|err| CacheError::Backend(err.to_string()))?;

        match raw {
            None => Ok(CacheEntry::Miss),
            Some(json) => {
                let payload: CachedPayload = serde_json::from_str(&json)
                    .map_err(|err| CacheError::Backend(err.to_string()))?;
                Ok(match payload {
                    CachedPayload::Hit(record) => CacheEntry::Hit(record),
                    CachedPayload::Negative => CacheEntry::Negative,
                })
            }
        }
    }

    async fn set(&self, record: &UrlRecord, ttl: Duration) -> Result<(), CacheError> {
        let payload = CachedPayload::Hit(record.clone());
        self.set_payload(&record.short_code, &payload, ttl).await
    }

    async fn set_negative(&self, code: &str, ttl: Duration) -> Result<(), CacheError> {
        self.set_payload(code, &CachedPayload::Negative, ttl).await
    }

    async fn delete(&self, code: &str) -> Result<(), CacheError> {
        let mut conn = self.manager.clone();
        conn.del::<_, ()>(self.cache_key(code))
            .await
            .map_err(|err| CacheError::Backend(err.to_string()))
    }
}
