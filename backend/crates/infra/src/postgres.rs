use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rust_gon_core::base62;
use rust_gon_core::domain::{RepoError, StorageError, UrlRecord, UrlRepository};
use rust_gon_core::id_obfuscator::IdObfuscator;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

const MAX_COLLISION_RETRIES: usize = 8;

#[derive(Debug, FromRow)]
struct UrlRow {
    short_code: String,
    long_url: String,
    user_id: Option<Uuid>,
    created_at: DateTime<Utc>,
    expires_at: Option<DateTime<Utc>>,
}

impl From<UrlRow> for UrlRecord {
    fn from(row: UrlRow) -> Self {
        Self {
            short_code: row.short_code,
            long_url: row.long_url,
            user_id: row.user_id,
            created_at: row.created_at,
            expires_at: row.expires_at,
        }
    }
}

#[derive(Clone)]
pub struct PostgresUrlRepository {
    pool: PgPool,
    obfuscator: IdObfuscator,
}

impl PostgresUrlRepository {
    pub fn new(pool: PgPool, obfuscator: IdObfuscator) -> Self {
        Self { pool, obfuscator }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub async fn run_migrations(&self) -> Result<(), sqlx::migrate::MigrateError> {
        sqlx::migrate!("../../migrations").run(&self.pool).await
    }

    async fn try_insert_url(
        &self,
        short_code: &str,
        long_url: &str,
        expires_at: Option<DateTime<Utc>>,
    ) -> Result<Option<UrlRecord>, RepoError> {
        let inserted: Option<UrlRow> = sqlx::query_as(
            r#"
            INSERT INTO urls (short_code, long_url, expires_at)
            VALUES ($1, $2, $3)
            ON CONFLICT (short_code) DO NOTHING
            RETURNING short_code, long_url, user_id, created_at, expires_at
            "#,
        )
        .bind(short_code)
        .bind(long_url)
        .bind(expires_at)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| RepoError::Storage(e.to_string()))?;

        Ok(inserted.map(Into::into))
    }
}

#[async_trait]
impl UrlRepository for PostgresUrlRepository {
    async fn create_with_generated_code(
        &self,
        long_url: &str,
        expires_at: Option<DateTime<Utc>>,
    ) -> Result<UrlRecord, RepoError> {
        for _ in 0..MAX_COLLISION_RETRIES {
            let next_id: i64 = sqlx::query_scalar("SELECT nextval('url_id_seq')")
                .fetch_one(&self.pool)
                .await
                .map_err(|e| RepoError::Storage(e.to_string()))?;

            let obfuscated = self
                .obfuscator
                .obfuscate(next_id as u64)
                .map_err(|e| RepoError::Storage(e.to_string()))?;
            let short_code = base62::encode(obfuscated);
            if let Some(record) = self
                .try_insert_url(&short_code, long_url, expires_at)
                .await?
            {
                return Ok(record);
            }
        }

        Err(RepoError::Storage(
            "exceeded maximum retries while generating short code".into(),
        ))
    }

    async fn create_with_alias(
        &self,
        alias: &str,
        long_url: &str,
        expires_at: Option<DateTime<Utc>>,
    ) -> Result<UrlRecord, RepoError> {
        self.try_insert_url(alias, long_url, expires_at)
            .await?
            .ok_or(RepoError::AliasAlreadyExists)
    }

    async fn find_active_by_code(
        &self,
        code: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<UrlRecord>, StorageError> {
        let row: Option<UrlRow> = sqlx::query_as(
            r#"
            SELECT short_code, long_url, user_id, created_at, expires_at
            FROM urls
            WHERE short_code = $1
              AND (expires_at IS NULL OR expires_at > $2)
            "#,
        )
        .bind(code)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        Ok(row.map(Into::into))
    }
}
