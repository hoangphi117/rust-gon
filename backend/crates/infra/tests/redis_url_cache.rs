use std::time::Duration;

use chrono::Utc;
use rust_gon_core::cache::{CacheEntry, UrlCache};
use rust_gon_core::domain::UrlRecord;
use rust_gon_infra::redis_cache::RedisUrlCache;
use uuid::Uuid;

async fn setup_cache() -> RedisUrlCache {
    let redis_url =
        std::env::var("REDIS_URL").expect("REDIS_URL must be set for Redis integration tests");
    RedisUrlCache::connect(&redis_url)
        .await
        .expect("failed to connect to Redis")
}

#[tokio::test]
async fn set_and_get_returns_hit() {
    let cache = setup_cache().await;
    let code = format!("hit-{}", Uuid::new_v4().simple());
    let record = UrlRecord {
        short_code: code.clone(),
        long_url: "https://example.com/cached".into(),
        user_id: None,
        created_at: Utc::now(),
        expires_at: None,
    };

    cache
        .set(&record, Duration::from_secs(60))
        .await
        .expect("set should succeed");

    let entry = cache.get(&code).await.expect("get should succeed");
    assert_eq!(entry, CacheEntry::Hit(record));

    let _ = cache.delete(&code).await;
}

#[tokio::test]
async fn get_missing_key_returns_miss() {
    let cache = setup_cache().await;
    let code = format!("miss-{}", Uuid::new_v4().simple());

    let entry = cache.get(&code).await.expect("get should succeed");
    assert_eq!(entry, CacheEntry::Miss);
}

#[tokio::test]
async fn set_negative_and_get_returns_negative() {
    let cache = setup_cache().await;
    let code = format!("neg-{}", Uuid::new_v4().simple());

    cache
        .set_negative(&code, Duration::from_secs(60))
        .await
        .expect("set_negative should succeed");

    let entry = cache.get(&code).await.expect("get should succeed");
    assert_eq!(entry, CacheEntry::Negative);

    let _ = cache.delete(&code).await;
}

#[tokio::test]
async fn entry_expires_after_ttl() {
    let cache = setup_cache().await;
    let code = format!("ttl-{}", Uuid::new_v4().simple());

    cache
        .set_negative(&code, Duration::from_secs(1))
        .await
        .expect("set_negative should succeed");

    tokio::time::sleep(Duration::from_millis(1200)).await;

    let entry = cache.get(&code).await.expect("get should succeed");
    assert_eq!(entry, CacheEntry::Miss);
}

#[tokio::test]
async fn delete_removes_positive_and_negative_entries() {
    let cache = setup_cache().await;
    let pos_code = format!("del-pos-{}", Uuid::new_v4().simple());
    let neg_code = format!("del-neg-{}", Uuid::new_v4().simple());

    let record = UrlRecord {
        short_code: pos_code.clone(),
        long_url: "https://example.com/delete-me".into(),
        user_id: None,
        created_at: Utc::now(),
        expires_at: None,
    };

    cache
        .set(&record, Duration::from_secs(60))
        .await
        .expect("set should succeed");
    cache
        .set_negative(&neg_code, Duration::from_secs(60))
        .await
        .expect("set_negative should succeed");

    cache.delete(&pos_code).await.expect("delete positive");
    cache.delete(&neg_code).await.expect("delete negative");

    assert_eq!(cache.get(&pos_code).await.unwrap(), CacheEntry::Miss);
    assert_eq!(cache.get(&neg_code).await.unwrap(), CacheEntry::Miss);
}
