use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rust_gon_core::auth::UrlCursor;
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
        user_id: Option<Uuid>,
    ) -> Result<Option<UrlRecord>, RepoError> {
        let inserted: Option<UrlRow> = sqlx::query_as(
            r#"
            INSERT INTO urls (short_code, long_url, expires_at, user_id)
            VALUES ($1, $2, $3, $4)
            ON CONFLICT (short_code) DO NOTHING
            RETURNING short_code, long_url, user_id, created_at, expires_at
            "#,
        )
        .bind(short_code)
        .bind(long_url)
        .bind(expires_at)
        .bind(user_id)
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
        user_id: Option<Uuid>,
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
                .try_insert_url(&short_code, long_url, expires_at, user_id)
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
        user_id: Option<Uuid>,
    ) -> Result<UrlRecord, RepoError> {
        self.try_insert_url(alias, long_url, expires_at, user_id)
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

    async fn list_by_user(
        &self,
        user_id: Uuid,
        limit: usize,
        cursor: Option<&UrlCursor>,
    ) -> Result<Vec<UrlRecord>, StorageError> {
        let limit_i64 = i64::try_from(limit).unwrap_or(100);
        let rows: Vec<UrlRow> = match cursor {
            None => {
                sqlx::query_as(
                    r#"
                    SELECT short_code, long_url, user_id, created_at, expires_at
                    FROM urls
                    WHERE user_id = $1
                    ORDER BY created_at DESC, short_code DESC
                    LIMIT $2
                    "#,
                )
                .bind(user_id)
                .bind(limit_i64)
                .fetch_all(&self.pool)
                .await
            }
            Some(c) => {
                sqlx::query_as(
                    r#"
                    SELECT short_code, long_url, user_id, created_at, expires_at
                    FROM urls
                    WHERE user_id = $1
                      AND (created_at, short_code) < ($2, $3)
                    ORDER BY created_at DESC, short_code DESC
                    LIMIT $4
                    "#,
                )
                .bind(user_id)
                .bind(c.created_at)
                .bind(&c.short_code)
                .bind(limit_i64)
                .fetch_all(&self.pool)
                .await
            }
        }
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn delete_by_user(&self, short_code: &str, user_id: Uuid) -> Result<bool, StorageError> {
        let res = sqlx::query(
            r#"
            DELETE FROM urls
            WHERE short_code = $1 AND user_id = $2
            "#,
        )
        .bind(short_code)
        .bind(user_id)
        .execute(&self.pool)
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        Ok(res.rows_affected() > 0)
    }
}
