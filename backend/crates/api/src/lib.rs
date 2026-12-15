use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use rust_gon_core::domain::{
    validate_alias, validate_expires_at, AliasValidationError, ExpiryValidationError, RepoError,
    StorageError, UrlRepository,
};
use rust_gon_core::validate_url::{validate_url, UrlValidationError};
use serde::{Deserialize, Serialize};

#[derive(Clone)]
pub struct AppState {
    pub repo: Arc<dyn UrlRepository>,
    pub public_base_url: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateUrlRequest {
    pub long_url: String,
    pub alias: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CreateUrlResponse {
    pub short_url: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ErrorResponse {
    pub error: String,
}

#[derive(Debug)]
enum ApiError {
    BadRequest(String),
    Conflict(String),
    NotFound(String),
    Internal(String),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            Self::BadRequest(msg) => (StatusCode::BAD_REQUEST, msg),
            Self::Conflict(msg) => (StatusCode::CONFLICT, msg),
            Self::NotFound(msg) => (StatusCode::NOT_FOUND, msg),
            Self::Internal(msg) => {
                tracing::error!(error = %msg, "internal api error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "lỗi hệ thống nội bộ".into(),
                )
            }
        };
        (status, Json(ErrorResponse { error: message })).into_response()
    }
}

impl From<UrlValidationError> for ApiError {
    fn from(err: UrlValidationError) -> Self {
        Self::BadRequest(err.to_string())
    }
}

impl From<AliasValidationError> for ApiError {
    fn from(err: AliasValidationError) -> Self {
        Self::BadRequest(err.to_string())
    }
}

impl From<ExpiryValidationError> for ApiError {
    fn from(err: ExpiryValidationError) -> Self {
        Self::BadRequest(err.to_string())
    }
}

impl From<RepoError> for ApiError {
    fn from(err: RepoError) -> Self {
        match err {
            RepoError::AliasAlreadyExists => Self::Conflict(err.to_string()),
            RepoError::Storage(msg) => Self::Internal(msg),
        }
    }
}

impl From<StorageError> for ApiError {
    fn from(err: StorageError) -> Self {
        Self::Internal(err.to_string())
    }
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/urls", post(create_url))
        .route("/{code}", get(redirect_url))
        .with_state(state)
}

async fn health() -> StatusCode {
    StatusCode::OK
}

async fn create_url(
    State(state): State<AppState>,
    Json(payload): Json<CreateUrlRequest>,
) -> Result<(StatusCode, Json<CreateUrlResponse>), ApiError> {
    let parsed_url = validate_url(&payload.long_url)?;
    validate_expires_at(payload.expires_at, Utc::now())?;

    let record = match payload.alias.as_deref() {
        Some(alias) => {
            validate_alias(alias)?;
            state
                .repo
                .create_with_alias(alias, parsed_url.as_str(), payload.expires_at)
                .await?
        }
        None => {
            state
                .repo
                .create_with_generated_code(parsed_url.as_str(), payload.expires_at)
                .await?
        }
    };

    let base = state.public_base_url.trim_end_matches('/');
    let short_url = format!("{base}/{}", record.short_code);
    Ok((StatusCode::CREATED, Json(CreateUrlResponse { short_url })))
}

async fn redirect_url(
    State(state): State<AppState>,
    Path(code): Path<String>,
) -> Result<Response, ApiError> {
    let record = state
        .repo
        .find_active_by_code(&code, Utc::now())
        .await?
        .ok_or_else(|| ApiError::NotFound("không tìm thấy đường dẫn hoặc đã hết hạn".into()))?;

    let location = HeaderValue::from_str(&record.long_url)
        .map_err(|err| ApiError::Internal(format!("invalid location header: {err}")))?;

    Ok((StatusCode::FOUND, [(header::LOCATION, location)]).into_response())
}
