use std::time::Duration;

use rust_gon_core::rate_limiter::{RateLimitConfig, RateLimitDecision, RateLimiter};
use rust_gon_infra::redis_rate_limiter::RedisRateLimiter;
use uuid::Uuid;

async fn setup_limiter(config: RateLimitConfig) -> RedisRateLimiter {
    let redis_url =
        std::env::var("REDIS_URL").expect("REDIS_URL must be set for Redis integration tests");
    RedisRateLimiter::connect(&redis_url, config)
        .await
        .expect("failed to connect to Redis")
}

#[tokio::test]
async fn allows_up_to_burst_then_denies_with_retry_after() {
    let limiter = setup_limiter(RateLimitConfig {
        refill_per_sec: 1.0,
        burst: 3,
    })
    .await;
    let key = format!("burst-{}", Uuid::new_v4().simple());

    for _ in 0..3 {
        assert_eq!(
            limiter.check(&key).await.unwrap(),
            RateLimitDecision::Allowed
        );
    }

    match limiter.check(&key).await.unwrap() {
        RateLimitDecision::Denied { retry_after } => {
            assert!(retry_after >= Duration::from_secs(1));
        }
        RateLimitDecision::Allowed => panic!("expected 4th request to be denied"),
    }
}

#[tokio::test]
async fn two_instances_sharing_redis_enforce_combined_limit() {
    let config = RateLimitConfig {
        refill_per_sec: 1.0,
        burst: 2,
    };
    let instance_a = setup_limiter(config).await;
    let instance_b = setup_limiter(config).await;
    let key = format!("shared-{}", Uuid::new_v4().simple());

    assert_eq!(
        instance_a.check(&key).await.unwrap(),
        RateLimitDecision::Allowed
    );
    assert_eq!(
        instance_b.check(&key).await.unwrap(),
        RateLimitDecision::Allowed
    );
    assert!(matches!(
        instance_a.check(&key).await.unwrap(),
        RateLimitDecision::Denied { .. }
    ));
}

#[tokio::test]
async fn refills_tokens_after_interval() {
    let limiter = setup_limiter(RateLimitConfig {
        refill_per_sec: 5.0,
        burst: 1,
    })
    .await;
    let key = format!("refill-{}", Uuid::new_v4().simple());

    assert_eq!(
        limiter.check(&key).await.unwrap(),
        RateLimitDecision::Allowed
    );
    assert!(matches!(
        limiter.check(&key).await.unwrap(),
        RateLimitDecision::Denied { .. }
    ));

    // At 5 tokens/sec, 250ms refills > 1 token.
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(
        limiter.check(&key).await.unwrap(),
        RateLimitDecision::Allowed
    );
}
