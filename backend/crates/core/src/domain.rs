use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

pub const MIN_ALIAS_LENGTH: usize = 3;
pub const MAX_ALIAS_LENGTH: usize = 64;
const RESERVED_ALIASES: &[&str] = &["urls", "health", "metrics", "app", "auth", "api-keys"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UrlRecord {
    pub short_code: String,
    pub long_url: String,
    pub user_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
}

impl UrlRecord {
    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.is_some_and(|exp| exp <= now)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AliasValidationError {
    #[error("alias length must be between {MIN_ALIAS_LENGTH} and {MAX_ALIAS_LENGTH} characters")]
    InvalidLength,
    #[error("alias may only contain ASCII letters, digits, '-' and '_'")]
    InvalidCharacter,
    #[error("alias conflicts with a reserved system path")]
    Reserved,
}

pub fn validate_alias(alias: &str) -> Result<(), AliasValidationError> {
    let len = alias.len();
    if !(MIN_ALIAS_LENGTH..=MAX_ALIAS_LENGTH).contains(&len) {
        return Err(AliasValidationError::InvalidLength);
    }
    if !alias
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(AliasValidationError::InvalidCharacter);
    }
    let lower = alias.to_ascii_lowercase();
    if RESERVED_ALIASES.contains(&lower.as_str()) {
        return Err(AliasValidationError::Reserved);
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ExpiryValidationError {
    #[error("expires_at must be in the future")]
    NotInFuture,
}

pub fn validate_expires_at(
    expires_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Result<(), ExpiryValidationError> {
    if expires_at.is_some_and(|exp| exp <= now) {
        return Err(ExpiryValidationError::NotInFuture);
    }
    Ok(())
}

#[derive(Debug, Error)]
pub enum RepoError {
    #[error("alias already exists")]
    AliasAlreadyExists,
    #[error("storage error: {0}")]
    Storage(String),
}

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("storage error: {0}")]
    Backend(String),
}

use crate::auth::UrlCursor;

#[async_trait]
pub trait UrlRepository: Send + Sync {
    async fn create_with_generated_code(
        &self,
        long_url: &str,
        expires_at: Option<DateTime<Utc>>,
        user_id: Option<Uuid>,
    ) -> Result<UrlRecord, RepoError>;

    async fn create_with_alias(
        &self,
        alias: &str,
        long_url: &str,
        expires_at: Option<DateTime<Utc>>,
        user_id: Option<Uuid>,
    ) -> Result<UrlRecord, RepoError>;

    async fn find_active_by_code(
        &self,
        code: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<UrlRecord>, StorageError>;

    async fn list_by_user(
        &self,
        user_id: Uuid,
        limit: usize,
        cursor: Option<&UrlCursor>,
    ) -> Result<Vec<UrlRecord>, StorageError>;

    async fn delete_by_user(&self, short_code: &str, user_id: Uuid) -> Result<bool, StorageError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn alias_validation_accepts_valid_aliases() {
        assert_eq!(validate_alias("my-link_1"), Ok(()));
        assert_eq!(validate_alias("abc"), Ok(()));
    }

    #[test]
    fn alias_validation_rejects_invalid_length_chars_and_reserved() {
        assert_eq!(
            validate_alias("ab"),
            Err(AliasValidationError::InvalidLength)
        );
        assert_eq!(
            validate_alias(&"a".repeat(MAX_ALIAS_LENGTH + 1)),
            Err(AliasValidationError::InvalidLength)
        );
        assert_eq!(
            validate_alias("bad/alias"),
            Err(AliasValidationError::InvalidCharacter)
        );
        assert_eq!(validate_alias("urls"), Err(AliasValidationError::Reserved));
        assert_eq!(
            validate_alias("HEALTH"),
            Err(AliasValidationError::Reserved)
        );
    }

    #[test]
    fn url_record_expiry_check() {
        let now = Utc::now();
        let active = UrlRecord {
            short_code: "0000001".into(),
            long_url: "https://example.com".into(),
            user_id: None,
            created_at: now - Duration::hours(1),
            expires_at: Some(now + Duration::minutes(10)),
        };
        let expired = UrlRecord {
            expires_at: Some(now - Duration::seconds(1)),
            ..active.clone()
        };
        let never_expires = UrlRecord {
            expires_at: None,
            ..active.clone()
        };

        assert!(!active.is_expired(now));
        assert!(expired.is_expired(now));
        assert!(!never_expires.is_expired(now));
    }

    #[test]
    fn expires_at_validation_requires_future_timestamp() {
        let now = Utc::now();
        assert_eq!(validate_expires_at(None, now), Ok(()));
        assert_eq!(
            validate_expires_at(Some(now + Duration::seconds(1)), now),
            Ok(())
        );
        assert_eq!(
            validate_expires_at(Some(now), now),
            Err(ExpiryValidationError::NotInFuture)
        );
        assert_eq!(
            validate_expires_at(Some(now - Duration::seconds(1)), now),
            Err(ExpiryValidationError::NotInFuture)
        );
    }
}
