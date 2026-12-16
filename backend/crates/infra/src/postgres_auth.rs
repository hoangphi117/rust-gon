use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rust_gon_core::auth::{
    ApiKeySummary, AuthError, AuthRepository, RefreshTokenRecord, User, UserWithPassword,
};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

#[derive(Debug, FromRow)]
struct UserRow {
    id: Uuid,
    email: String,
    created_at: DateTime<Utc>,
}

impl From<UserRow> for User {
    fn from(row: UserRow) -> Self {
        Self {
            id: row.id,
            email: row.email,
            created_at: row.created_at,
        }
    }
}

#[derive(Debug, FromRow)]
struct UserWithPasswordRow {
    id: Uuid,
    email: String,
    password_hash: String,
    created_at: DateTime<Utc>,
}

impl From<UserWithPasswordRow> for UserWithPassword {
    fn from(row: UserWithPasswordRow) -> Self {
        Self {
            user: User {
                id: row.id,
                email: row.email,
                created_at: row.created_at,
            },
            password_hash: row.password_hash,
        }
    }
}

#[derive(Debug, FromRow)]
struct RefreshTokenRow {
    id: Uuid,
    user_id: Uuid,
    expires_at: DateTime<Utc>,
    revoked_at: Option<DateTime<Utc>>,
}

impl From<RefreshTokenRow> for RefreshTokenRecord {
    fn from(row: RefreshTokenRow) -> Self {
        Self {
            id: row.id,
            user_id: row.user_id,
            expires_at: row.expires_at,
            revoked_at: row.revoked_at,
        }
    }
}

#[derive(Debug, FromRow)]
struct ApiKeyRow {
    id: Uuid,
    name: String,
    key_prefix: String,
    last_used_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

impl From<ApiKeyRow> for ApiKeySummary {
    fn from(row: ApiKeyRow) -> Self {
        Self {
            id: row.id,
            name: row.name,
            key_prefix: row.key_prefix,
            last_used_at: row.last_used_at,
            created_at: row.created_at,
        }
    }
}

#[derive(Debug, FromRow)]
struct ApiKeyAuthRow {
    key_id: Uuid,
    user_id: Uuid,
    email: String,
    user_created_at: DateTime<Utc>,
}

#[derive(Clone)]
pub struct PostgresAuthRepository {
    pool: PgPool,
}

impl PostgresAuthRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn is_unique_violation(err: &sqlx::Error) -> bool {
    matches!(
        err,
        sqlx::Error::Database(db_err) if db_err.code().as_deref() == Some("23505")
    )
}

#[async_trait]
impl AuthRepository for PostgresAuthRepository {
    async fn create_user(&self, email: &str, password_hash: &str) -> Result<User, AuthError> {
        let id = Uuid::new_v4();
        let row: UserRow = sqlx::query_as(
            r#"
            INSERT INTO users (id, email, password_hash)
            VALUES ($1, $2, $3)
            RETURNING id, email, created_at
            "#,
        )
        .bind(id)
        .bind(email)
        .bind(password_hash)
        .fetch_one(&self.pool)
        .await
        .map_err(|err| {
            if is_unique_violation(&err) {
                AuthError::EmailAlreadyExists
            } else {
                AuthError::Backend(err.to_string())
            }
        })?;

        Ok(row.into())
    }

    async fn find_user_by_email(&self, email: &str) -> Result<Option<UserWithPassword>, AuthError> {
        let row: Option<UserWithPasswordRow> = sqlx::query_as(
            r#"
            SELECT id, email, password_hash, created_at
            FROM users
            WHERE email = $1
            "#,
        )
        .bind(email)
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| AuthError::Backend(err.to_string()))?;

        Ok(row.map(Into::into))
    }

    async fn find_user_by_id(&self, user_id: Uuid) -> Result<Option<User>, AuthError> {
        let row: Option<UserRow> = sqlx::query_as(
            r#"
            SELECT id, email, created_at
            FROM users
            WHERE id = $1
            "#,
        )
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| AuthError::Backend(err.to_string()))?;

        Ok(row.map(Into::into))
    }

    async fn update_user_password(
        &self,
        user_id: Uuid,
        password_hash: &str,
    ) -> Result<(), AuthError> {
        sqlx::query(
            r#"
            UPDATE users
            SET password_hash = $2
            WHERE id = $1
            "#,
        )
        .bind(user_id)
        .bind(password_hash)
        .execute(&self.pool)
        .await
        .map_err(|err| AuthError::Backend(err.to_string()))?;

        Ok(())
    }

    async fn store_refresh_token(
        &self,
        user_id: Uuid,
        token_hash: &str,
        expires_at: DateTime<Utc>,
    ) -> Result<Uuid, AuthError> {
        let id = Uuid::new_v4();
        sqlx::query(
            r#"
            INSERT INTO refresh_tokens (id, user_id, token_hash, expires_at)
            VALUES ($1, $2, $3, $4)
            "#,
        )
        .bind(id)
        .bind(user_id)
        .bind(token_hash)
        .bind(expires_at)
        .execute(&self.pool)
        .await
        .map_err(|err| AuthError::Backend(err.to_string()))?;

        Ok(id)
    }

    async fn find_refresh_token_by_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<RefreshTokenRecord>, AuthError> {
        let row: Option<RefreshTokenRow> = sqlx::query_as(
            r#"
            SELECT id, user_id, expires_at, revoked_at
            FROM refresh_tokens
            WHERE token_hash = $1
            "#,
        )
        .bind(token_hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| AuthError::Backend(err.to_string()))?;

        Ok(row.map(Into::into))
    }

    async fn revoke_refresh_token(&self, token_id: Uuid) -> Result<(), AuthError> {
        sqlx::query(
            r#"
            UPDATE refresh_tokens
            SET revoked_at = NOW()
            WHERE id = $1 AND revoked_at IS NULL
            "#,
        )
        .bind(token_id)
        .execute(&self.pool)
        .await
        .map_err(|err| AuthError::Backend(err.to_string()))?;

        Ok(())
    }

    async fn revoke_all_refresh_tokens_for_user(&self, user_id: Uuid) -> Result<(), AuthError> {
        sqlx::query(
            r#"
            UPDATE refresh_tokens
            SET revoked_at = NOW()
            WHERE user_id = $1 AND revoked_at IS NULL
            "#,
        )
        .bind(user_id)
        .execute(&self.pool)
        .await
        .map_err(|err| AuthError::Backend(err.to_string()))?;

        Ok(())
    }

    async fn create_api_key(
        &self,
        user_id: Uuid,
        name: &str,
        key_prefix: &str,
        key_hash: &str,
    ) -> Result<ApiKeySummary, AuthError> {
        let id = Uuid::new_v4();
        let row: ApiKeyRow = sqlx::query_as(
            r#"
            INSERT INTO api_keys (id, user_id, name, key_prefix, key_hash)
            VALUES ($1, $2, $3, $4, $5)
            RETURNING id, name, key_prefix, last_used_at, created_at
            "#,
        )
        .bind(id)
        .bind(user_id)
        .bind(name)
        .bind(key_prefix)
        .bind(key_hash)
        .fetch_one(&self.pool)
        .await
        .map_err(|err| AuthError::Backend(err.to_string()))?;

        Ok(row.into())
    }

    async fn list_api_keys_for_user(&self, user_id: Uuid) -> Result<Vec<ApiKeySummary>, AuthError> {
        let rows: Vec<ApiKeyRow> = sqlx::query_as(
            r#"
            SELECT id, name, key_prefix, last_used_at, created_at
            FROM api_keys
            WHERE user_id = $1 AND revoked_at IS NULL
            ORDER BY created_at DESC
            "#,
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|err| AuthError::Backend(err.to_string()))?;

        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn find_active_user_by_api_key_hash(
        &self,
        key_hash: &str,
    ) -> Result<Option<(Uuid, User)>, AuthError> {
        let row: Option<ApiKeyAuthRow> = sqlx::query_as(
            r#"
            SELECT
                k.id AS key_id,
                u.id AS user_id,
                u.email AS email,
                u.created_at AS user_created_at
            FROM api_keys k
            INNER JOIN users u ON u.id = k.user_id
            WHERE k.key_hash = $1 AND k.revoked_at IS NULL
            "#,
        )
        .bind(key_hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| AuthError::Backend(err.to_string()))?;

        Ok(row.map(|r| {
            (
                r.key_id,
                User {
                    id: r.user_id,
                    email: r.email,
                    created_at: r.user_created_at,
                },
            )
        }))
    }

    async fn touch_api_key_last_used(
        &self,
        key_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<(), AuthError> {
        sqlx::query(
            r#"
            UPDATE api_keys
            SET last_used_at = $2
            WHERE id = $1
            "#,
        )
        .bind(key_id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|err| AuthError::Backend(err.to_string()))?;

        Ok(())
    }

    async fn revoke_api_key(&self, key_id: Uuid, user_id: Uuid) -> Result<bool, AuthError> {
        let res = sqlx::query(
            r#"
            UPDATE api_keys
            SET revoked_at = NOW()
            WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL
            "#,
        )
        .bind(key_id)
        .bind(user_id)
        .execute(&self.pool)
        .await
        .map_err(|err| AuthError::Backend(err.to_string()))?;

        Ok(res.rows_affected() > 0)
    }
}
