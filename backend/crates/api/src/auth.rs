use axum::extract::{FromRequestParts, Path, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Duration, Utc};
use rust_gon_core::auth::{
    generate_api_key, generate_refresh_token, hash_password, hash_token,
    normalize_and_validate_api_key_name, normalize_and_validate_email, validate_password,
    verify_password, ApiKeySummary, User, ACCESS_TOKEN_TTL_SECS, REFRESH_TOKEN_TTL_SECS,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{ApiError, AppState, ErrorResponse};

pub const ACCESS_COOKIE_NAME: &str = "rg_access";
pub const REFRESH_COOKIE_NAME: &str = "rg_refresh";

#[derive(Debug, Deserialize)]
pub struct AuthCredentialsRequest {
    pub email: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct UserResponse {
    pub id: Uuid,
    pub email: String,
    pub created_at: DateTime<Utc>,
}

impl From<User> for UserResponse {
    fn from(user: User) -> Self {
        Self {
            id: user.id,
            email: user.email,
            created_at: user.created_at,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct CreateApiKeyRequest {
    pub name: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ApiKeySummaryResponse {
    pub id: Uuid,
    pub name: String,
    pub key_prefix: String,
    pub last_used_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl From<ApiKeySummary> for ApiKeySummaryResponse {
    fn from(item: ApiKeySummary) -> Self {
        Self {
            id: item.id,
            name: item.name,
            key_prefix: item.key_prefix,
            last_used_at: item.last_used_at,
            created_at: item.created_at,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CreateApiKeyResponse {
    pub id: Uuid,
    pub name: String,
    pub key_prefix: String,
    pub api_key: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ListApiKeysResponse {
    pub items: Vec<ApiKeySummaryResponse>,
}

/// Extractor that requires a valid session cookie or personal API key.
#[derive(Debug, Clone)]
pub struct AuthUser(pub User);

/// Extractor that authenticates when credentials are present, or yields `None` for anonymous callers.
#[derive(Debug, Clone)]
pub struct OptionalAuthUser(pub Option<User>);

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let user = resolve_auth_user(&parts.headers, state, true)
            .await?
            .ok_or_else(|| ApiError::Unauthorized("authentication required".into()))?;
        Ok(Self(user))
    }
}

impl FromRequestParts<AppState> for OptionalAuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let user = resolve_auth_user(&parts.headers, state, false).await?;
        Ok(Self(user))
    }
}

async fn resolve_auth_user(
    headers: &HeaderMap,
    state: &AppState,
    strict: bool,
) -> Result<Option<User>, ApiError> {
    if let Some(auth_header) = headers.get(header::AUTHORIZATION) {
        let raw = auth_header
            .to_str()
            .map_err(|_| ApiError::Unauthorized("invalid authorization header".into()))?
            .trim();

        let Some((scheme, token)) = raw.split_once(' ') else {
            return Err(ApiError::Unauthorized(
                "invalid authorization header".into(),
            ));
        };
        let token = token.trim();
        if !scheme.eq_ignore_ascii_case("bearer") || !token.starts_with("rg_") {
            return Err(ApiError::Unauthorized("invalid API key".into()));
        }

        let key_hash = hash_token(token);
        let found = state
            .auth_repo
            .find_active_user_by_api_key_hash(&key_hash)
            .await?;

        let Some((key_id, user)) = found else {
            return Err(ApiError::Unauthorized("invalid or revoked API key".into()));
        };

        let auth_repo = state.auth_repo.clone();
        tokio::spawn(async move {
            if let Err(err) = auth_repo.touch_api_key_last_used(key_id, Utc::now()).await {
                tracing::debug!(error = %err, key_id = %key_id, "failed to update api key last_used_at");
            }
        });

        return Ok(Some(user));
    }

    if let Some(access_token) = parse_cookie(headers, ACCESS_COOKIE_NAME) {
        match state.jwt_service.verify_access_token(access_token) {
            Ok(claims) => {
                if let Some(user) = state.auth_repo.find_user_by_id(claims.sub).await? {
                    return Ok(Some(user));
                }
                if strict {
                    return Err(ApiError::Unauthorized("session invalid".into()));
                }
                return Ok(None);
            }
            Err(_) => {
                if strict {
                    return Err(ApiError::Unauthorized("invalid or expired session".into()));
                }
                return Ok(None);
            }
        }
    }

    if strict {
        Err(ApiError::Unauthorized("authentication required".into()))
    } else {
        Ok(None)
    }
}

pub fn parse_cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    for value in headers.get_all(header::COOKIE) {
        let Ok(raw) = value.to_str() else {
            continue;
        };
        for part in raw.split(';') {
            let trimmed = part.trim();
            if let Some((k, v)) = trimmed.split_once('=') {
                if k.trim() == name {
                    let val = v.trim();
                    if !val.is_empty() {
                        return Some(val);
                    }
                }
            }
        }
    }
    None
}

fn format_cookie(
    name: &str,
    value: &str,
    path: &str,
    max_age_secs: i64,
    secure: bool,
) -> Result<HeaderValue, ApiError> {
    let secure_attr = if secure { "; Secure" } else { "" };
    let header_str = format!(
        "{name}={value}; HttpOnly; SameSite=Lax; Path={path}; Max-Age={max_age_secs}{secure_attr}"
    );
    HeaderValue::from_str(&header_str)
        .map_err(|err| ApiError::Internal(format!("invalid set-cookie header: {err}")))
}

fn clear_session_cookies(secure: bool) -> Result<HeaderMap, ApiError> {
    let mut headers = HeaderMap::new();
    headers.append(
        header::SET_COOKIE,
        format_cookie(ACCESS_COOKIE_NAME, "", "/", 0, secure)?,
    );
    headers.append(
        header::SET_COOKIE,
        format_cookie(REFRESH_COOKIE_NAME, "", "/auth", 0, secure)?,
    );
    Ok(headers)
}

async fn issue_session_cookies(
    state: &AppState,
    user: &User,
    now: DateTime<Utc>,
) -> Result<HeaderMap, ApiError> {
    let access_token = state.jwt_service.sign_access_token(user, now)?;
    let refresh = generate_refresh_token();
    let refresh_expires_at = now + Duration::seconds(REFRESH_TOKEN_TTL_SECS);
    state
        .auth_repo
        .store_refresh_token(user.id, &refresh.hash, refresh_expires_at)
        .await?;

    let mut headers = HeaderMap::new();
    headers.append(
        header::SET_COOKIE,
        format_cookie(
            ACCESS_COOKIE_NAME,
            &access_token,
            "/",
            ACCESS_TOKEN_TTL_SECS,
            state.cookie_secure,
        )?,
    );
    headers.append(
        header::SET_COOKIE,
        format_cookie(
            REFRESH_COOKIE_NAME,
            &refresh.plaintext,
            "/auth",
            REFRESH_TOKEN_TTL_SECS,
            state.cookie_secure,
        )?,
    );
    Ok(headers)
}

pub async fn register(
    State(state): State<AppState>,
    Json(payload): Json<AuthCredentialsRequest>,
) -> Result<(StatusCode, HeaderMap, Json<UserResponse>), ApiError> {
    let email = normalize_and_validate_email(&payload.email)?;
    validate_password(&payload.password)?;

    let password = payload.password;
    let password_hash = tokio::task::spawn_blocking(move || hash_password(&password))
        .await
        .map_err(|err| ApiError::Internal(format!("password hashing task failed: {err}")))??;

    let user = state.auth_repo.create_user(&email, &password_hash).await?;
    let cookies = issue_session_cookies(&state, &user, Utc::now()).await?;

    Ok((StatusCode::CREATED, cookies, Json(UserResponse::from(user))))
}

pub async fn login(
    State(state): State<AppState>,
    Json(payload): Json<AuthCredentialsRequest>,
) -> Result<(StatusCode, HeaderMap, Json<UserResponse>), ApiError> {
    let email = normalize_and_validate_email(&payload.email)
        .map_err(|_| ApiError::Unauthorized("invalid email or password".into()))?;

    let Some(user_with_pw) = state.auth_repo.find_user_by_email(&email).await? else {
        return Err(ApiError::Unauthorized("invalid email or password".into()));
    };

    let password = payload.password;
    let stored_hash = user_with_pw.password_hash;
    let is_valid = tokio::task::spawn_blocking(move || verify_password(&password, &stored_hash))
        .await
        .map_err(|err| ApiError::Internal(format!("password verify task failed: {err}")))?;

    if !is_valid {
        return Err(ApiError::Unauthorized("invalid email or password".into()));
    }

    let cookies = issue_session_cookies(&state, &user_with_pw.user, Utc::now()).await?;
    Ok((
        StatusCode::OK,
        cookies,
        Json(UserResponse::from(user_with_pw.user)),
    ))
}

pub async fn refresh(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let Some(raw_refresh) = parse_cookie(&headers, REFRESH_COOKIE_NAME) else {
        return Err(ApiError::Unauthorized("missing refresh token".into()));
    };

    let token_hash = hash_token(raw_refresh);
    let Some(record) = state
        .auth_repo
        .find_refresh_token_by_hash(&token_hash)
        .await?
    else {
        return Err(ApiError::Unauthorized("invalid refresh token".into()));
    };

    let now = Utc::now();
    if record.revoked_at.is_some() {
        // Refresh token reuse detected: revoke every active session for this user.
        state
            .auth_repo
            .revoke_all_refresh_tokens_for_user(record.user_id)
            .await?;
        let clear = clear_session_cookies(state.cookie_secure)?;
        return Ok((
            StatusCode::UNAUTHORIZED,
            clear,
            Json(ErrorResponse {
                error: "refresh token reuse detected; all sessions revoked".into(),
            }),
        )
            .into_response());
    }

    if record.expires_at <= now {
        let clear = clear_session_cookies(state.cookie_secure)?;
        return Ok((
            StatusCode::UNAUTHORIZED,
            clear,
            Json(ErrorResponse {
                error: "refresh token expired".into(),
            }),
        )
            .into_response());
    }

    state.auth_repo.revoke_refresh_token(record.id).await?;

    let Some(user) = state.auth_repo.find_user_by_id(record.user_id).await? else {
        let clear = clear_session_cookies(state.cookie_secure)?;
        return Ok((
            StatusCode::UNAUTHORIZED,
            clear,
            Json(ErrorResponse {
                error: "account not found".into(),
            }),
        )
            .into_response());
    };

    let cookies = issue_session_cookies(&state, &user, now).await?;
    Ok((StatusCode::OK, cookies, Json(UserResponse::from(user))).into_response())
}

pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<(StatusCode, HeaderMap), ApiError> {
    if let Some(raw_refresh) = parse_cookie(&headers, REFRESH_COOKIE_NAME) {
        let token_hash = hash_token(raw_refresh);
        if let Ok(Some(record)) = state
            .auth_repo
            .find_refresh_token_by_hash(&token_hash)
            .await
        {
            let _ = state.auth_repo.revoke_refresh_token(record.id).await;
        }
    }

    let clear = clear_session_cookies(state.cookie_secure)?;
    Ok((StatusCode::NO_CONTENT, clear))
}

pub async fn me(AuthUser(user): AuthUser) -> Json<UserResponse> {
    Json(UserResponse::from(user))
}

pub async fn change_password(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Json(payload): Json<ChangePasswordRequest>,
) -> Result<(StatusCode, HeaderMap), ApiError> {
    validate_password(&payload.new_password)?;
    if payload.new_password == payload.current_password {
        return Err(ApiError::BadRequest(
            "new password must be different from current password".into(),
        ));
    }

    let Some(user_with_pw) = state.auth_repo.find_user_by_email(&user.email).await? else {
        return Err(ApiError::Unauthorized("account not found".into()));
    };

    let current_password = payload.current_password;
    let stored_hash = user_with_pw.password_hash;
    let is_valid =
        tokio::task::spawn_blocking(move || verify_password(&current_password, &stored_hash))
            .await
            .map_err(|err| ApiError::Internal(format!("password verify task failed: {err}")))?;

    if !is_valid {
        return Err(ApiError::Unauthorized(
            "current password is incorrect".into(),
        ));
    }

    let new_password = payload.new_password;
    let new_hash = tokio::task::spawn_blocking(move || hash_password(&new_password))
        .await
        .map_err(|err| ApiError::Internal(format!("password hashing task failed: {err}")))??;

    state
        .auth_repo
        .update_user_password(user.id, &new_hash)
        .await?;
    state
        .auth_repo
        .revoke_all_refresh_tokens_for_user(user.id)
        .await?;

    let cookies = issue_session_cookies(&state, &user, Utc::now()).await?;
    Ok((StatusCode::NO_CONTENT, cookies))
}

pub async fn create_api_key(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Json(payload): Json<CreateApiKeyRequest>,
) -> Result<(StatusCode, Json<CreateApiKeyResponse>), ApiError> {
    let name = normalize_and_validate_api_key_name(&payload.name)?;
    let generated = generate_api_key();
    let summary = state
        .auth_repo
        .create_api_key(user.id, &name, &generated.prefix, &generated.hash)
        .await?;

    Ok((
        StatusCode::CREATED,
        Json(CreateApiKeyResponse {
            id: summary.id,
            name: summary.name,
            key_prefix: summary.key_prefix,
            api_key: generated.plaintext,
            created_at: summary.created_at,
        }),
    ))
}

pub async fn list_api_keys(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
) -> Result<Json<ListApiKeysResponse>, ApiError> {
    let items = state.auth_repo.list_api_keys_for_user(user.id).await?;
    Ok(Json(ListApiKeysResponse {
        items: items.into_iter().map(Into::into).collect(),
    }))
}

pub async fn revoke_api_key(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let revoked = state.auth_repo.revoke_api_key(id, user.id).await?;
    if revoked {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound("api key not found".into()))
    }
}
