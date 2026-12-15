CREATE TABLE IF NOT EXISTS click_events (
    event_id UUID,
    short_code String,
    clicked_at DateTime64(3, 'UTC'),
    ip_hash Nullable(String),
    user_agent Nullable(String),
    referer Nullable(String)
)
ENGINE = MergeTree
PARTITION BY toYYYYMM(clicked_at)
ORDER BY (short_code, clicked_at)
