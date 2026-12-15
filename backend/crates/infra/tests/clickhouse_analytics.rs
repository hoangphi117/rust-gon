use chrono::{Duration, Utc};
use rust_gon_core::analytics::{hash_ip, AnalyticsRepository, ClickEvent};
use rust_gon_infra::clickhouse::{ClickHouseAnalyticsRepository, ClickHouseConfig};
use uuid::Uuid;

async fn setup_repo() -> ClickHouseAnalyticsRepository {
    let config = ClickHouseConfig {
        url: std::env::var("CLICKHOUSE_URL").expect("CLICKHOUSE_URL must be set"),
        database: std::env::var("CLICKHOUSE_DB").unwrap_or_else(|_| "rustgon".into()),
        user: std::env::var("CLICKHOUSE_USER").unwrap_or_else(|_| "rustgon".into()),
        password: std::env::var("CLICKHOUSE_PASSWORD").unwrap_or_default(),
    };
    let repo = ClickHouseAnalyticsRepository::new(config).expect("build ClickHouse client");
    repo.ensure_schema()
        .await
        .expect("ensure ClickHouse schema");
    repo
}

#[tokio::test]
async fn insert_batch_and_get_stats_returns_exact_count_and_last_timestamp() {
    let repo = setup_repo().await;
    let code = format!("ch-{}", Uuid::new_v4().simple());
    let t1 = Utc::now() - Duration::seconds(10);
    let t2 = Utc::now();

    let events = vec![
        ClickEvent {
            event_id: Uuid::new_v4(),
            short_code: code.clone(),
            clicked_at: t1,
            ip_hash: Some(hash_ip("198.51.100.1", "salt")),
            user_agent: Some("agent-1".into()),
            referer: None,
        },
        ClickEvent {
            event_id: Uuid::new_v4(),
            short_code: code.clone(),
            clicked_at: t2,
            ip_hash: Some(hash_ip("198.51.100.2", "salt")),
            user_agent: Some("agent-2".into()),
            referer: Some("https://example.com".into()),
        },
    ];

    repo.insert_batch(&events)
        .await
        .expect("insert_batch should succeed");

    let stats = repo
        .get_stats(&code)
        .await
        .expect("get_stats should succeed");
    assert_eq!(stats.short_code, code);
    assert_eq!(stats.total_clicks, 2);
    assert!(stats.last_clicked_at.is_some());
}

#[tokio::test]
async fn get_stats_for_unclicked_code_returns_zero_and_none() {
    let repo = setup_repo().await;
    let code = format!("zero-{}", Uuid::new_v4().simple());

    let stats = repo
        .get_stats(&code)
        .await
        .expect("get_stats should succeed");
    assert_eq!(stats.short_code, code);
    assert_eq!(stats.total_clicks, 0);
    assert_eq!(stats.last_clicked_at, None);
}
