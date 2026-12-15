use async_trait::async_trait;
use chrono::DateTime;
use reqwest::Client;
use rust_gon_core::analytics::{AnalyticsError, AnalyticsRepository, ClickEvent, ClickStats};
use serde::{Deserialize, Serialize};

const CLICK_EVENTS_DDL: &str =
    include_str!("../../../migrations/clickhouse/0001_create_click_events.sql");

#[derive(Debug, Clone)]
pub struct ClickHouseConfig {
    pub url: String,
    pub database: String,
    pub user: String,
    pub password: String,
}

#[derive(Clone)]
pub struct ClickHouseAnalyticsRepository {
    client: Client,
    config: ClickHouseConfig,
}

#[derive(Serialize)]
struct ClickRow<'a> {
    event_id: String,
    short_code: &'a str,
    clicked_at: String,
    ip_hash: Option<&'a str>,
    user_agent: Option<&'a str>,
    referer: Option<&'a str>,
}

#[derive(Deserialize)]
struct StatsQueryResponse {
    data: Vec<StatsRow>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum JsonU64 {
    Number(u64),
    Text(String),
}

impl JsonU64 {
    fn into_u64(self) -> Result<u64, AnalyticsError> {
        match self {
            Self::Number(n) => Ok(n),
            Self::Text(s) => s
                .parse::<u64>()
                .map_err(|err| AnalyticsError::Backend(err.to_string())),
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum JsonI64 {
    Number(i64),
    Text(String),
}

impl JsonI64 {
    fn into_i64(self) -> Result<i64, AnalyticsError> {
        match self {
            Self::Number(n) => Ok(n),
            Self::Text(s) => s
                .parse::<i64>()
                .map_err(|err| AnalyticsError::Backend(err.to_string())),
        }
    }
}

#[derive(Deserialize)]
struct StatsRow {
    total_clicks: JsonU64,
    last_clicked_at_ms: Option<JsonI64>,
}

impl ClickHouseAnalyticsRepository {
    pub fn new(config: ClickHouseConfig) -> Result<Self, AnalyticsError> {
        let client = Client::builder()
            .build()
            .map_err(|err| AnalyticsError::Backend(err.to_string()))?;
        Ok(Self { client, config })
    }

    fn base_url(&self) -> &str {
        self.config.url.trim_end_matches('/')
    }

    async fn execute_ddl(&self, database: Option<&str>, sql: &str) -> Result<(), AnalyticsError> {
        let mut req = self
            .client
            .post(format!("{}/", self.base_url()))
            .header("X-ClickHouse-User", &self.config.user)
            .header("X-ClickHouse-Key", &self.config.password)
            .body(sql.to_string());

        if let Some(db) = database {
            req = req.query(&[("database", db)]);
        }

        let resp = req
            .send()
            .await
            .map_err(|err| AnalyticsError::Backend(err.to_string()))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(AnalyticsError::Backend(format!(
                "ClickHouse DDL failed ({status}): {text}"
            )));
        }

        Ok(())
    }

    pub async fn ensure_schema(&self) -> Result<(), AnalyticsError> {
        let db = &self.config.database;
        if !db.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') || db.is_empty() {
            return Err(AnalyticsError::Backend(
                "invalid ClickHouse database identifier".into(),
            ));
        }

        self.execute_ddl(None, &format!("CREATE DATABASE IF NOT EXISTS {db}"))
            .await?;
        self.execute_ddl(Some(db), CLICK_EVENTS_DDL).await
    }
}

#[async_trait]
impl AnalyticsRepository for ClickHouseAnalyticsRepository {
    async fn insert_batch(&self, events: &[ClickEvent]) -> Result<(), AnalyticsError> {
        if events.is_empty() {
            return Ok(());
        }

        let mut body = String::with_capacity(events.len() * 160);
        for event in events {
            let row = ClickRow {
                event_id: event.event_id.to_string(),
                short_code: &event.short_code,
                clicked_at: event.clicked_at.format("%Y-%m-%d %H:%M:%S%.3f").to_string(),
                ip_hash: event.ip_hash.as_deref(),
                user_agent: event.user_agent.as_deref(),
                referer: event.referer.as_deref(),
            };
            let line = serde_json::to_string(&row)
                .map_err(|err| AnalyticsError::Backend(err.to_string()))?;
            body.push_str(&line);
            body.push('\n');
        }

        let resp = self
            .client
            .post(format!("{}/", self.base_url()))
            .header("X-ClickHouse-User", &self.config.user)
            .header("X-ClickHouse-Key", &self.config.password)
            .query(&[
                ("database", self.config.database.as_str()),
                ("query", "INSERT INTO click_events FORMAT JSONEachRow"),
            ])
            .body(body)
            .send()
            .await
            .map_err(|err| AnalyticsError::Backend(err.to_string()))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(AnalyticsError::Backend(format!(
                "ClickHouse insert_batch failed ({status}): {text}"
            )));
        }

        Ok(())
    }

    async fn get_stats(&self, short_code: &str) -> Result<ClickStats, AnalyticsError> {
        let query = "SELECT count() AS total_clicks, if(count() > 0, toUnixTimestamp64Milli(max(clicked_at)), NULL) AS last_clicked_at_ms FROM click_events WHERE short_code = {code:String} FORMAT JSON";

        let resp = self
            .client
            .post(format!("{}/", self.base_url()))
            .header("X-ClickHouse-User", &self.config.user)
            .header("X-ClickHouse-Key", &self.config.password)
            .query(&[
                ("database", self.config.database.as_str()),
                ("param_code", short_code),
            ])
            .body(query)
            .send()
            .await
            .map_err(|err| AnalyticsError::Backend(err.to_string()))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(AnalyticsError::Backend(format!(
                "ClickHouse get_stats failed ({status}): {text}"
            )));
        }

        let body = resp
            .text()
            .await
            .map_err(|err| AnalyticsError::Backend(err.to_string()))?;
        let parsed: StatsQueryResponse = serde_json::from_str(&body).map_err(|err| {
            AnalyticsError::Backend(format!("ClickHouse JSON decode failed: {err}; body={body}"))
        })?;

        let row = parsed.data.into_iter().next().ok_or_else(|| {
            AnalyticsError::Backend("ClickHouse get_stats returned empty result set".into())
        })?;

        let total_clicks = row.total_clicks.into_u64()?;

        let last_clicked_at = match row.last_clicked_at_ms {
            Some(raw_ms) => {
                let ms = raw_ms.into_i64()?;
                let dt = DateTime::from_timestamp_millis(ms).ok_or_else(|| {
                    AnalyticsError::Backend(format!("invalid ClickHouse timestamp millis: {ms}"))
                })?;
                Some(dt)
            }
            None => None,
        };

        Ok(ClickStats {
            short_code: short_code.to_string(),
            total_clicks,
            last_clicked_at,
        })
    }
}
