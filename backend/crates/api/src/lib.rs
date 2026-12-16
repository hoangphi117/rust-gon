pub mod analytics;
pub mod metrics;
pub mod rate_limit;

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use metrics_exporter_prometheus::PrometheusHandle;
use rust_gon_core::analytics::{
    hash_ip, AnalyticsError, AnalyticsRepository, ClickEvent, ClickStats,
};
use rust_gon_core::domain::{
    validate_alias, validate_expires_at, AliasValidationError, ExpiryValidationError, RepoError,
    StorageError,
};
use rust_gon_core::qr::{
    generate_qr_styled, QrCorners, QrError, QrFormat, QrFrame, QrPattern, QrStyle, RgbColor,
    DEFAULT_QR_SIZE, MAX_QR_SIZE, MIN_QR_SIZE,
};
use rust_gon_core::rate_limiter::RateLimiter;
use rust_gon_core::service::CachedUrlService;
use rust_gon_core::validate_url::{validate_url, UrlValidationError};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::analytics::AsyncClickPublisher;

#[derive(Clone)]
pub struct AppState {
    pub service: Arc<CachedUrlService>,
    pub rate_limiter: Arc<dyn RateLimiter>,
    pub analytics_repo: Arc<dyn AnalyticsRepository>,
    pub click_publisher: AsyncClickPublisher,
    pub analytics_ip_salt: String,
    pub public_base_url: String,
    pub metrics_handle: PrometheusHandle,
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
pub struct UrlStatsResponse {
    pub short_code: String,
    pub total_clicks: u64,
    pub last_clicked_at: Option<DateTime<Utc>>,
}

impl From<ClickStats> for UrlStatsResponse {
    fn from(stats: ClickStats) -> Self {
        Self {
            short_code: stats.short_code,
            total_clicks: stats.total_clicks,
            last_clicked_at: stats.last_clicked_at,
        }
    }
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
                    "internal server error".into(),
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

impl From<AnalyticsError> for ApiError {
    fn from(err: AnalyticsError) -> Self {
        Self::Internal(err.to_string())
    }
}

impl From<QrError> for ApiError {
    fn from(err: QrError) -> Self {
        match err {
            QrError::InvalidFormat(_)
            | QrError::InvalidSize { .. }
            | QrError::InvalidPattern(_)
            | QrError::InvalidCorners(_)
            | QrError::InvalidFrame(_)
            | QrError::InvalidColor(_) => Self::BadRequest(err.to_string()),
            QrError::EncodeFailed(msg) => Self::Internal(msg),
        }
    }
}

#[derive(Debug, Deserialize)]
struct QrQuery {
    format: Option<String>,
    size: Option<u32>,
    download: Option<bool>,
    color: Option<String>,
    pattern: Option<String>,
    corners: Option<String>,
    frame: Option<String>,
}

pub fn build_router(state: AppState) -> Router {
    let post_urls = post(create_url).route_layer(middleware::from_fn_with_state(
        state.clone(),
        rate_limit::enforce_rate_limit,
    ));

    Router::new()
        .route("/health", get(health))
        .route("/metrics", get(prometheus_metrics))
        .route("/urls", post_urls)
        .route("/urls/{code}/stats", get(get_url_stats))
        .route("/urls/{code}/qr", get(get_url_qr))
        .route("/{code}", get(redirect_url))
        .layer(middleware::from_fn(metrics::track_http_metrics))
        .with_state(state)
}

async fn health() -> StatusCode {
    StatusCode::OK
}

async fn prometheus_metrics(State(state): State<AppState>) -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"),
        )],
        state.metrics_handle.render(),
    )
}

async fn create_url(
    State(state): State<AppState>,
    Json(payload): Json<CreateUrlRequest>,
) -> Result<(StatusCode, Json<CreateUrlResponse>), ApiError> {
    let now = Utc::now();
    let parsed_url = validate_url(&payload.long_url)?;
    validate_expires_at(payload.expires_at, now)?;

    let record = match payload.alias.as_deref() {
        Some(alias) => {
            validate_alias(alias)?;
            state
                .service
                .create_with_alias(alias, parsed_url.as_str(), payload.expires_at, now)
                .await?
        }
        None => {
            state
                .service
                .create_with_generated_code(parsed_url.as_str(), payload.expires_at, now)
                .await?
        }
    };

    let base = state.public_base_url.trim_end_matches('/');
    let short_url = format!("{base}/{}", record.short_code);
    Ok((StatusCode::CREATED, Json(CreateUrlResponse { short_url })))
}

fn header_value_opt(headers: &HeaderMap, name: header::HeaderName) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

async fn redirect_url(
    State(state): State<AppState>,
    Path(code): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let now = Utc::now();
    let record = state
        .service
        .resolve_redirect(&code, now)
        .await?
        .ok_or_else(|| ApiError::NotFound("short link not found or expired".into()))?;

    let location = HeaderValue::from_str(&record.long_url)
        .map_err(|err| ApiError::Internal(format!("invalid location header: {err}")))?;

    let ip_hash = headers
        .get("x-real-ip")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|ip| hash_ip(ip, &state.analytics_ip_salt));

    let event = ClickEvent {
        event_id: Uuid::new_v4(),
        short_code: record.short_code,
        clicked_at: now,
        ip_hash,
        user_agent: header_value_opt(&headers, header::USER_AGENT),
        referer: header_value_opt(&headers, header::REFERER),
    };
    state.click_publisher.try_publish(event);

    Ok((StatusCode::FOUND, [(header::LOCATION, location)]).into_response())
}

async fn get_url_stats(
    State(state): State<AppState>,
    Path(code): Path<String>,
) -> Result<Json<UrlStatsResponse>, ApiError> {
    let _record = state
        .service
        .resolve_redirect(&code, Utc::now())
        .await?
        .ok_or_else(|| ApiError::NotFound("short link not found or expired".into()))?;

    let stats = state.analytics_repo.get_stats(&code).await?;
    Ok(Json(UrlStatsResponse::from(stats)))
}

async fn get_url_qr(
    State(state): State<AppState>,
    Path(code): Path<String>,
    Query(query): Query<QrQuery>,
) -> Result<Response, ApiError> {
    let format = match query.format.as_deref() {
        Some(raw) => QrFormat::parse(raw)?,
        None => QrFormat::Svg,
    };
    let size = query.size.unwrap_or(DEFAULT_QR_SIZE);
    if !(MIN_QR_SIZE..=MAX_QR_SIZE).contains(&size) {
        return Err(QrError::InvalidSize {
            min: MIN_QR_SIZE,
            max: MAX_QR_SIZE,
        }
        .into());
    }
    let style = QrStyle {
        color: match query.color.as_deref() {
            Some(raw) => RgbColor::parse_hex(raw)?,
            None => RgbColor::default(),
        },
        pattern: match query.pattern.as_deref() {
            Some(raw) => QrPattern::parse(raw)?,
            None => QrPattern::default(),
        },
        corners: match query.corners.as_deref() {
            Some(raw) => QrCorners::parse(raw)?,
            None => QrCorners::default(),
        },
        frame: match query.frame.as_deref() {
            Some(raw) => QrFrame::parse(raw)?,
            None => QrFrame::default(),
        },
    };

    let record = state
        .service
        .resolve_redirect(&code, Utc::now())
        .await?
        .ok_or_else(|| ApiError::NotFound("short link not found or expired".into()))?;

    let base = state.public_base_url.trim_end_matches('/');
    let short_url = format!("{base}/{}", record.short_code);
    let body = generate_qr_styled(&short_url, format, size, style)?;

    let mut response = (
        StatusCode::OK,
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static(format.content_type()),
            ),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=3600"),
            ),
        ],
        body,
    )
        .into_response();

    if query.download.unwrap_or(false) {
        let filename = format!(
            "attachment; filename=\"rust-gon-{}.{}\"",
            record.short_code,
            format.extension()
        );
        if let Ok(disposition) = HeaderValue::from_str(&filename) {
            response
                .headers_mut()
                .insert(header::CONTENT_DISPOSITION, disposition);
        }
    }

    Ok(response)
}
