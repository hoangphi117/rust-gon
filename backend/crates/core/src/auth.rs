use argon2::password_hash::rand_core::OsRng as ArgonOsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use async_trait::async_trait;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use uuid::Uuid;

pub const MIN_PASSWORD_LEN: usize = 8;
pub const MAX_PASSWORD_LEN: usize = 128;
pub const MAX_EMAIL_LEN: usize = 254;
pub const MAX_API_KEY_NAME_LEN: usize = 64;
pub const ACCESS_TOKEN_TTL_SECS: i64 = 15 * 60;
pub const REFRESH_TOKEN_TTL_SECS: i64 = 7 * 24 * 60 * 60;
pub const API_KEY_PREFIX: &str = "rg_";
pub const REFRESH_TOKEN_PREFIX: &str = "rgr_";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserWithPassword {
    pub user: User,
    pub password_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefreshTokenRecord {
    pub id: Uuid,
    pub user_id: Uuid,
    pub expires_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiKeySummary {
    pub id: Uuid,
    pub name: String,
    pub key_prefix: String,
    pub last_used_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedToken {
    pub plaintext: String,
    pub prefix: String,
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AuthError {
    #[error("invalid email address")]
    InvalidEmail,
    #[error("password must be between {MIN_PASSWORD_LEN} and {MAX_PASSWORD_LEN} characters")]
    InvalidPassword,
    #[error("API key name must be between 1 and {MAX_API_KEY_NAME_LEN} characters")]
    InvalidApiKeyName,
    #[error("email already registered")]
    EmailAlreadyExists,
    #[error("invalid email or password")]
    InvalidCredentials,
    #[error("authentication required")]
    Unauthorized,
    #[error("invalid pagination cursor")]
    InvalidCursor,
    #[error("JWT_SECRET must not be empty")]
    EmptyJwtSecret,
    #[error("auth backend error: {0}")]
    Backend(String),
}

pub fn normalize_and_validate_email(raw: &str) -> Result<String, AuthError> {
    let email = raw.trim().to_ascii_lowercase();
    if email.is_empty() || email.len() > MAX_EMAIL_LEN || email.chars().any(char::is_whitespace) {
        return Err(AuthError::InvalidEmail);
    }
    let Some((local, domain)) = email.split_once('@') else {
        return Err(AuthError::InvalidEmail);
    };
    if local.is_empty()
        || domain.is_empty()
        || domain.contains('@')
        || !domain.contains('.')
        || domain.starts_with('.')
        || domain.ends_with('.')
    {
        return Err(AuthError::InvalidEmail);
    }
    Ok(email)
}

pub fn validate_password(password: &str) -> Result<(), AuthError> {
    let len = password.chars().count();
    if !(MIN_PASSWORD_LEN..=MAX_PASSWORD_LEN).contains(&len) {
        return Err(AuthError::InvalidPassword);
    }
    Ok(())
}

pub fn normalize_and_validate_api_key_name(raw: &str) -> Result<String, AuthError> {
    let name = raw.trim();
    let len = name.chars().count();
    if len == 0 || len > MAX_API_KEY_NAME_LEN {
        return Err(AuthError::InvalidApiKeyName);
    }
    Ok(name.to_string())
}

pub fn hash_password(password: &str) -> Result<String, AuthError> {
    validate_password(password)?;
    let salt = SaltString::generate(&mut ArgonOsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|err| AuthError::Backend(err.to_string()))
}

pub fn verify_password(password: &str, password_hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(password_hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

pub fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    hex::encode(digest)
}

fn generate_prefixed_token(prefix: &str) -> GeneratedToken {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let encoded = URL_SAFE_NO_PAD.encode(bytes);
    let plaintext = format!("{prefix}{encoded}");
    let display_prefix: String = plaintext.chars().take(12).collect();
    let hash = hash_token(&plaintext);
    GeneratedToken {
        plaintext,
        prefix: display_prefix,
        hash,
    }
}

pub fn generate_api_key() -> GeneratedToken {
    generate_prefixed_token(API_KEY_PREFIX)
}

pub fn generate_refresh_token() -> GeneratedToken {
    generate_prefixed_token(REFRESH_TOKEN_PREFIX)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessClaims {
    pub sub: Uuid,
    pub email: String,
    pub iat: i64,
    pub exp: i64,
}

#[derive(Clone)]
pub struct JwtService {
    encoding_key: EncodingKey,
    decoding_key: DecodingKey,
}

impl JwtService {
    pub fn from_secret(secret: &str) -> Result<Self, AuthError> {
        if secret.trim().is_empty() {
            return Err(AuthError::EmptyJwtSecret);
        }
        let bytes = secret.as_bytes();
        Ok(Self {
            encoding_key: EncodingKey::from_secret(bytes),
            decoding_key: DecodingKey::from_secret(bytes),
        })
    }

    pub fn sign_access_token(&self, user: &User, now: DateTime<Utc>) -> Result<String, AuthError> {
        let iat = now.timestamp();
        let claims = AccessClaims {
            sub: user.id,
            email: user.email.clone(),
            iat,
            exp: iat + ACCESS_TOKEN_TTL_SECS,
        };
        encode(&Header::new(Algorithm::HS256), &claims, &self.encoding_key)
            .map_err(|err| AuthError::Backend(err.to_string()))
    }

    pub fn verify_access_token(&self, token: &str) -> Result<AccessClaims, AuthError> {
        let mut validation = Validation::new(Algorithm::HS256);
        validation.leeway = 0;
        decode::<AccessClaims>(token, &self.decoding_key, &validation)
            .map(|data| data.claims)
            .map_err(|_| AuthError::Unauthorized)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UrlCursor {
    pub created_at: DateTime<Utc>,
    pub short_code: String,
}

impl UrlCursor {
    pub fn encode(&self) -> Result<String, AuthError> {
        let json = serde_json::to_vec(self).map_err(|err| AuthError::Backend(err.to_string()))?;
        Ok(URL_SAFE_NO_PAD.encode(json))
    }

    pub fn decode(raw: &str) -> Result<Self, AuthError> {
        let bytes = URL_SAFE_NO_PAD
            .decode(raw.trim())
            .map_err(|_| AuthError::InvalidCursor)?;
        serde_json::from_slice(&bytes).map_err(|_| AuthError::InvalidCursor)
    }
}

#[async_trait]
pub trait AuthRepository: Send + Sync {
    async fn create_user(&self, email: &str, password_hash: &str) -> Result<User, AuthError>;
    async fn find_user_by_email(&self, email: &str) -> Result<Option<UserWithPassword>, AuthError>;
    async fn find_user_by_id(&self, user_id: Uuid) -> Result<Option<User>, AuthError>;
    async fn update_user_password(
        &self,
        user_id: Uuid,
        password_hash: &str,
    ) -> Result<(), AuthError>;

    async fn store_refresh_token(
        &self,
        user_id: Uuid,
        token_hash: &str,
        expires_at: DateTime<Utc>,
    ) -> Result<Uuid, AuthError>;
    async fn find_refresh_token_by_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<RefreshTokenRecord>, AuthError>;
    async fn revoke_refresh_token(&self, token_id: Uuid) -> Result<(), AuthError>;
    async fn revoke_all_refresh_tokens_for_user(&self, user_id: Uuid) -> Result<(), AuthError>;

    async fn create_api_key(
        &self,
        user_id: Uuid,
        name: &str,
        key_prefix: &str,
        key_hash: &str,
    ) -> Result<ApiKeySummary, AuthError>;
    async fn list_api_keys_for_user(&self, user_id: Uuid) -> Result<Vec<ApiKeySummary>, AuthError>;
    async fn find_active_user_by_api_key_hash(
        &self,
        key_hash: &str,
    ) -> Result<Option<(Uuid, User)>, AuthError>;
    async fn touch_api_key_last_used(
        &self,
        key_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<(), AuthError>;
    async fn revoke_api_key(&self, key_id: Uuid, user_id: Uuid) -> Result<bool, AuthError>;
}

#[cfg(test)]
mod tests {
    use chrono::Duration;

    use super::*;

    #[test]
    fn email_and_password_and_api_key_name_validation() {
        assert_eq!(
            normalize_and_validate_email("  Alice@Example.COM "),
            Ok("alice@example.com".into())
        );
        assert_eq!(
            normalize_and_validate_email("not-an-email"),
            Err(AuthError::InvalidEmail)
        );
        assert_eq!(
            normalize_and_validate_email("a@localhost"),
            Err(AuthError::InvalidEmail)
        );
        assert_eq!(validate_password("short"), Err(AuthError::InvalidPassword));
        assert_eq!(validate_password("validpass123"), Ok(()));
        assert_eq!(
            normalize_and_validate_api_key_name("  CI Bot  "),
            Ok("CI Bot".into())
        );
        assert_eq!(
            normalize_and_validate_api_key_name("   "),
            Err(AuthError::InvalidApiKeyName)
        );
    }

    #[test]
    fn argon2id_password_hash_and_verify_roundtrip() {
        let hashed = hash_password("super-secret-pass").expect("hash should succeed");
        assert!(hashed.starts_with("$argon2id$"));
        assert!(verify_password("super-secret-pass", &hashed));
        assert!(!verify_password("wrong-password", &hashed));
    }

    #[test]
    fn jwt_sign_and_verify_rejects_wrong_secret_and_expired() {
        let jwt = JwtService::from_secret("super-strong-jwt-secret-key-32bytes").unwrap();
        let other = JwtService::from_secret("different-jwt-secret-key-32bytes").unwrap();
        let user = User {
            id: Uuid::new_v4(),
            email: "alice@example.com".into(),
            created_at: Utc::now(),
        };

        let token = jwt.sign_access_token(&user, Utc::now()).unwrap();
        let claims = jwt.verify_access_token(&token).unwrap();
        assert_eq!(claims.sub, user.id);
        assert_eq!(claims.email, user.email);

        assert_eq!(
            other.verify_access_token(&token).unwrap_err(),
            AuthError::Unauthorized
        );

        let expired_token = jwt
            .sign_access_token(
                &user,
                Utc::now() - Duration::seconds(ACCESS_TOKEN_TTL_SECS + 5),
            )
            .unwrap();
        assert_eq!(
            jwt.verify_access_token(&expired_token).unwrap_err(),
            AuthError::Unauthorized
        );
    }

    #[test]
    fn generated_tokens_have_prefix_and_matching_sha256_hash() {
        let api_key = generate_api_key();
        assert!(api_key.plaintext.starts_with(API_KEY_PREFIX));
        assert_eq!(api_key.prefix.len(), 12);
        assert_eq!(api_key.hash, hash_token(&api_key.plaintext));
        assert_eq!(api_key.hash.len(), 64);

        let refresh = generate_refresh_token();
        assert!(refresh.plaintext.starts_with(REFRESH_TOKEN_PREFIX));
        assert_eq!(refresh.hash, hash_token(&refresh.plaintext));
    }

    #[test]
    fn url_cursor_roundtrip_and_invalid_cursor() {
        let cursor = UrlCursor {
            created_at: Utc::now(),
            short_code: "y3kSlSM".into(),
        };
        let encoded = cursor.encode().unwrap();
        assert_eq!(UrlCursor::decode(&encoded).unwrap(), cursor);
        assert_eq!(
            UrlCursor::decode("!!!not-base64!!!"),
            Err(AuthError::InvalidCursor)
        );
    }
}
