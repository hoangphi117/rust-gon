use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use rust_gon_core::rate_limiter::RateLimitDecision;

use crate::metrics::record_rate_limit_decision;
use crate::{AppState, ErrorResponse};

fn extract_client_ip(headers: &HeaderMap, peer: Option<SocketAddr>) -> String {
    if let Some(real_ip) = headers
        .get("x-real-ip")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return real_ip.to_string();
    }

    if let Some(addr) = peer {
        return addr.ip().to_string();
    }

    "unknown".to_string()
}

pub async fn enforce_rate_limit(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0);
    let client_ip = extract_client_ip(req.headers(), peer);

    match state.rate_limiter.check(&client_ip).await {
        Ok(RateLimitDecision::Allowed) => {
            record_rate_limit_decision("allowed");
            next.run(req).await
        }
        Ok(RateLimitDecision::Denied { retry_after }) => {
            record_rate_limit_decision("denied");
            let retry_secs = retry_after.as_secs().max(1);
            let mut res = (
                StatusCode::TOO_MANY_REQUESTS,
                Json(ErrorResponse {
                    error: "rate limit exceeded".into(),
                }),
            )
                .into_response();
            if let Ok(val) = HeaderValue::from_str(&retry_secs.to_string()) {
                res.headers_mut().insert(header::RETRY_AFTER, val);
            }
            res
        }
        Err(err) => {
            tracing::warn!(error = %err, client_ip = %client_ip, "rate limiter error; failing open");
            record_rate_limit_decision("error");
            next.run(req).await
        }
    }
}
