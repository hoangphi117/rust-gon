use std::time::Duration;

use async_trait::async_trait;
use redis::aio::ConnectionManager;
use redis::Script;
use rust_gon_core::rate_limiter::{
    RateLimitConfig, RateLimitDecision, RateLimitError, RateLimiter,
};

const DEFAULT_KEY_PREFIX: &str = "rl:";

const TOKEN_BUCKET_LUA: &str = r#"
local key = KEYS[1]
local capacity = tonumber(ARGV[1])
local refill_rate = tonumber(ARGV[2])
local ttl_ms = tonumber(ARGV[3])

local now = redis.call('TIME')
local now_ms = tonumber(now[1]) * 1000 + math.floor(tonumber(now[2]) / 1000)

local data = redis.call('HMGET', key, 'tokens', 'ts')
local tokens = tonumber(data[1])
local last_ts = tonumber(data[2])

if tokens == nil or last_ts == nil then
    tokens = capacity
    last_ts = now_ms
else
    local elapsed_ms = math.max(0, now_ms - last_ts)
    tokens = math.min(capacity, tokens + (elapsed_ms / 1000.0) * refill_rate)
    last_ts = now_ms
end

local allowed = 0
local retry_after_secs = 0
if tokens >= 1.0 then
    tokens = tokens - 1.0
    allowed = 1
else
    local deficit = 1.0 - tokens
    retry_after_secs = math.max(1, math.ceil(deficit / refill_rate))
end

redis.call('HMSET', key, 'tokens', string.format('%.6f', tokens), 'ts', last_ts)
redis.call('PEXPIRE', key, ttl_ms)
return {allowed, retry_after_secs}
"#;

#[derive(Clone)]
pub struct RedisRateLimiter {
    manager: ConnectionManager,
    config: RateLimitConfig,
    key_prefix: String,
    script: Script,
}

impl RedisRateLimiter {
    pub async fn connect(redis_url: &str, config: RateLimitConfig) -> Result<Self, RateLimitError> {
        let client = redis::Client::open(redis_url)
            .map_err(|err| RateLimitError::Backend(err.to_string()))?;
        let manager = ConnectionManager::new(client)
            .await
            .map_err(|err| RateLimitError::Backend(err.to_string()))?;

        Ok(Self {
            manager,
            config,
            key_prefix: DEFAULT_KEY_PREFIX.to_string(),
            script: Script::new(TOKEN_BUCKET_LUA),
        })
    }

    fn key(&self, client_key: &str) -> String {
        format!("{}{}", self.key_prefix, client_key)
    }

    fn ttl_ms(&self) -> u64 {
        let capacity = f64::from(self.config.burst.max(1));
        let refill = self.config.refill_per_sec.max(f64::EPSILON);
        let fill_ms = ((capacity / refill) * 1000.0).ceil() as u64;
        fill_ms.saturating_mul(2).max(1_000)
    }
}

#[async_trait]
impl RateLimiter for RedisRateLimiter {
    async fn check(&self, key: &str) -> Result<RateLimitDecision, RateLimitError> {
        let capacity = f64::from(self.config.burst.max(1));
        let refill_rate = self.config.refill_per_sec.max(f64::EPSILON);
        let ttl_ms = self.ttl_ms();

        let mut conn = self.manager.clone();
        let (allowed, retry_after_secs): (i64, u64) = self
            .script
            .key(self.key(key))
            .arg(capacity)
            .arg(refill_rate)
            .arg(ttl_ms)
            .invoke_async(&mut conn)
            .await
            .map_err(|err| RateLimitError::Backend(err.to_string()))?;

        if allowed == 1 {
            Ok(RateLimitDecision::Allowed)
        } else {
            Ok(RateLimitDecision::Denied {
                retry_after: Duration::from_secs(retry_after_secs.max(1)),
            })
        }
    }
}
