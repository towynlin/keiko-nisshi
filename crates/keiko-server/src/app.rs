//! HTTP routes: `POST /api/checkin`, `GET /healthz`, and the web auth routes in `auth`.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Extension, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use subtle::ConstantTimeEq;

use crate::auth::{self, LinkKey};

/// TLS parameters of the connection a request arrived on.
#[derive(Clone, Debug)]
pub struct ConnInfo {
    pub kx_group: String,
    pub tls_version: String,
    pub cipher_suite: String,
    pub alpn: Option<String>,
}

#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    /// SHA-256 of the ingest token. The token itself is never stored.
    pub ingest_token_sha256: [u8; 32],
    /// Limits `POST /api/checkin`.
    pub limiter: Arc<RateLimiter>,
    /// SHA-256 of the web login token. Never accepted by `/api/checkin`.
    pub login_token_sha256: [u8; 32],
    /// Limits `POST /login`.
    pub login_limiter: Arc<RateLimiter>,
    /// HMAC key for signed links.
    pub link_key: LinkKey,
    /// Expected `Origin` of state-changing requests, e.g. `https://keiko.example.com`.
    pub origin: String,
}

/// Fixed-window, global, in-memory rate limiter.
pub struct RateLimiter {
    max: u32,
    window: Duration,
    state: Mutex<(Instant, u32)>,
}

impl RateLimiter {
    pub fn new(max: u32, window: Duration) -> Self {
        Self {
            max,
            window,
            state: Mutex::new((Instant::now(), 0)),
        }
    }

    pub fn allow(&self) -> bool {
        let mut s = self.state.lock().unwrap();
        if s.0.elapsed() >= self.window {
            *s = (Instant::now(), 0);
        }
        s.1 += 1;
        s.1 <= self.max
    }
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route(
            "/api/checkin",
            post(checkin).layer(DefaultBodyLimit::max(MAX_BODY_BYTES)),
        )
        .route("/", get(auth::home))
        .route(
            "/login",
            get(auth::login_page)
                .post(auth::login)
                .layer(DefaultBodyLimit::max(MAX_BODY_BYTES)),
        )
        .route("/logout", post(auth::logout))
        .layer(middleware::from_fn_with_state(state.clone(), auth::csrf))
        .layer(middleware::from_fn(auth::security_headers))
        .with_state(state)
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Event {
    Arrive,
    Leave,
    Manual,
}

impl Event {
    fn as_str(&self) -> &'static str {
        match self {
            Event::Arrive => "arrive",
            Event::Leave => "leave",
            Event::Manual => "manual",
        }
    }
}

/// Larger request bodies get `413` before they're read.
pub const MAX_BODY_BYTES: usize = 1024;
/// Longer `device_time` values get `400`.
pub const MAX_DEVICE_TIME_CHARS: usize = 64;

/// Unknown fields are rejected. No containers or polymorphic types;
/// size is bounded by `MAX_BODY_BYTES`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckinBody {
    event: Event,
    device_time: Option<String>,
}

fn authorized(headers: &HeaderMap, expected_sha256: &[u8; 32]) -> bool {
    let Some(token) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    else {
        return false;
    };
    let actual: [u8; 32] = Sha256::digest(token.trim().as_bytes()).into();
    actual.ct_eq(expected_sha256).into()
}

fn error(status: StatusCode, msg: &str) -> Response {
    (
        status,
        Json(serde_json::json!({ "ok": false, "error": msg })),
    )
        .into_response()
}

async fn checkin(
    State(state): State<AppState>,
    Extension(conn): Extension<Arc<ConnInfo>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !state.limiter.allow() {
        return error(StatusCode::TOO_MANY_REQUESTS, "rate limited");
    }
    if !authorized(&headers, &state.ingest_token_sha256) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    if body.len() > MAX_BODY_BYTES {
        return error(StatusCode::PAYLOAD_TOO_LARGE, "payload too large");
    }
    let Ok(body) = serde_json::from_slice::<CheckinBody>(&body) else {
        return error(StatusCode::BAD_REQUEST, "bad request");
    };
    if body
        .device_time
        .as_ref()
        .is_some_and(|t| t.chars().count() > MAX_DEVICE_TIME_CHARS)
    {
        return error(StatusCode::BAD_REQUEST, "bad request");
    }
    let id = uuid::Uuid::now_v7().to_string();
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok());
    let result = sqlx::query(
        "INSERT INTO checkin_events \
         (id, received_at, event, device_time, kx_group, tls_version, cipher_suite, user_agent) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(crate::now_rfc3339())
    .bind(body.event.as_str())
    .bind(&body.device_time)
    .bind(&conn.kx_group)
    .bind(&conn.tls_version)
    .bind(&conn.cipher_suite)
    .bind(user_agent)
    .execute(&state.db)
    .await;
    if let Err(e) = result {
        tracing::error!(error = %e, "insert checkin_events failed");
        return error(StatusCode::INTERNAL_SERVER_ERROR, "storage error");
    }
    tracing::info!(
        id,
        event = body.event.as_str(),
        kx_group = conn.kx_group,
        "checkin"
    );
    Json(serde_json::json!({ "ok": true, "id": id, "kx_group": conn.kx_group })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limiter_caps_window() {
        let l = RateLimiter::new(2, Duration::from_secs(60));
        assert!(l.allow());
        assert!(l.allow());
        assert!(!l.allow());
    }

    #[test]
    fn auth_requires_matching_bearer() {
        let expected: [u8; 32] = Sha256::digest(b"secret").into();
        let mut h = HeaderMap::new();
        assert!(!authorized(&h, &expected));
        h.insert(header::AUTHORIZATION, "Bearer wrong".parse().unwrap());
        assert!(!authorized(&h, &expected));
        h.insert(header::AUTHORIZATION, "secret".parse().unwrap());
        assert!(!authorized(&h, &expected));
        h.insert(header::AUTHORIZATION, "Bearer secret".parse().unwrap());
        assert!(authorized(&h, &expected));
    }
}
