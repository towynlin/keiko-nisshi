//! HTTP routes: `POST /api/checkin`, `GET /healthz`, `GET /` (redirects to `/app/`),
//! the web auth routes in `auth`, the pages in `web`, the PWA and `GET /api/me` in
//! `web_app`, the rank APIs in `ranks`, `POST /api/sync` in `sync`, the write API
//! in `write`, and web push in `push`.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Extension, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use subtle::ConstantTimeEq;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use keiko_core::sync::HOME_DOJO_ID;
use keiko_core::{CheckinEvent, LastSession, SessionAction, SessionType, session_action};

use crate::auth::{self, LinkKey};
use crate::push::{self, Pusher, Reminder};
use crate::{ranks, store, sync, web, web_app, write};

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
    /// Timezone of the home dōjō (`HOME_DOJO_TZ`); sets `sessions.local_date`.
    pub home_tz: TimeZone,
    /// `PASSKEY_STRICT`: accept only ML-DSA passkeys.
    pub passkey_strict: bool,
    /// Sends web pushes.
    pub pusher: Arc<Pusher>,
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
        .route("/api/me", get(web_app::me))
        .route("/api/progress", get(ranks::progress))
        .route("/api/requirements", get(ranks::requirements))
        .merge(web_app::routes())
        .merge(push::routes())
        .route(
            "/api/checkin",
            post(checkin).layer(DefaultBodyLimit::max(MAX_BODY_BYTES)),
        )
        .route(
            "/api/sync",
            post(sync::sync).layer(DefaultBodyLimit::max(sync::MAX_SYNC_BYTES)),
        )
        .route("/", get(|| async { Redirect::to("/app/") }))
        .route(
            "/api/sessions/{session_id}/write",
            get(write::get_write)
                .post(write::post_write)
                .layer(DefaultBodyLimit::max(write::MAX_BODY_BYTES)),
        )
        .route(
            "/login",
            get(auth::login_page)
                .post(auth::login)
                .layer(DefaultBodyLimit::max(MAX_BODY_BYTES)),
        )
        .route("/logout", post(auth::logout))
        .route("/style.css", get(web::layout::style))
        // Passkeys: /passkeys, /passkeys.js, /passkeys/{id}/delete, /api/passkeys/*.
        .merge(web::passkeys::routes())
        .layer(middleware::from_fn_with_state(state.clone(), auth::csrf))
        .layer(middleware::from_fn(auth::security_headers))
        .with_state(state)
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Event {
    Arrive,
    Leave,
    Nfc,
    /// Logged only; changes no session.
    Manual,
}

impl Event {
    fn as_str(self) -> &'static str {
        match self {
            Event::Arrive => "arrive",
            Event::Leave => "leave",
            Event::Nfc => "nfc",
            Event::Manual => "manual",
        }
    }

    fn checkin(self) -> Option<CheckinEvent> {
        match self {
            Event::Arrive => Some(CheckinEvent::Arrive),
            Event::Leave => Some(CheckinEvent::Leave),
            Event::Nfc => Some(CheckinEvent::Nfc),
            Event::Manual => None,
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
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok());
    let raw = RawCheckin {
        event: body.event,
        device_time: body.device_time.as_deref(),
        user_agent,
        conn: &conn,
    };
    let reply = match record_checkin(&state, &raw).await {
        Ok(reply) => reply,
        Err(e) => {
            tracing::error!(error = %e, "checkin write failed");
            return error(StatusCode::INTERNAL_SERVER_ERROR, "storage error");
        }
    };
    tracing::info!(
        id = reply.id,
        event = body.event.as_str(),
        session_id = reply.session_id,
        kx_group = conn.kx_group,
        "checkin"
    );
    if let ReplyKind::Leave { reminder } = reply.kind {
        tracing::info!(?reminder, session_id = reply.session_id, "leave");
    }
    let mut json = serde_json::json!({
        "ok": true,
        "id": reply.id,
        "kx_group": conn.kx_group,
        "session_id": reply.session_id,
    });
    match reply.kind {
        ReplyKind::Logged => {}
        ReplyKind::Arrive { intention } => {
            json["message"] = match &intention {
                Some(i) => format!("Today: {}", one_line(i)),
                None => "Have a good class.".to_owned(),
            }
            .into();
            json["intention"] = intention.into();
        }
        ReplyKind::Leave { reminder } => {
            if let Some(sid) = &reply.session_id {
                json["write_url"] = format!(
                    "{}/app/write/{sid}?{}",
                    state.origin,
                    auth::link_query(&state.link_key, sid)
                )
                .into();
            }
            // Not the push's question: tapping a Shortcut's notification can't open the app.
            json["message"] = match reminder {
                Reminder::Scheduled => "Reminder to write in 30 minutes.",
                Reminder::AlreadySent => "You already got a reminder to write.",
                Reminder::AlreadyWritten => "Already written, so no reminder.",
                Reminder::NoDevice => "No reminder: turn on Notifications in the app.",
            }
            .into();
        }
    }
    Json(json).into_response()
}

/// Collapse whitespace runs (including newlines) to single spaces.
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

struct RawCheckin<'a> {
    event: Event,
    device_time: Option<&'a str>,
    user_agent: Option<&'a str>,
    conn: &'a ConnInfo,
}

struct Reply {
    id: String,
    session_id: Option<String>,
    kind: ReplyKind,
}

enum ReplyKind {
    Logged,
    Arrive { intention: Option<String> },
    Leave { reminder: Reminder },
}

/// Log the raw event, then apply it to the home dōjō's sessions, in one transaction.
async fn record_checkin(state: &AppState, raw: &RawCheckin<'_>) -> Result<Reply, sqlx::Error> {
    let at = Timestamp::now();
    let id = uuid::Uuid::now_v7().to_string();
    // IMMEDIATE takes the write lock up front, so concurrent check-ins serialize.
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "INSERT INTO checkin_events \
         (id, received_at, event, device_time, kx_group, tls_version, cipher_suite, user_agent) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(crate::rfc3339(at))
    .bind(raw.event.as_str())
    .bind(raw.device_time)
    .bind(&raw.conn.kx_group)
    .bind(&raw.conn.tls_version)
    .bind(&raw.conn.cipher_suite)
    .bind(raw.user_agent)
    .execute(&mut *tx)
    .await?;
    let Some(event) = raw.event.checkin() else {
        tx.commit().await?;
        return Ok(Reply {
            id,
            session_id: None,
            kind: ReplyKind::Logged,
        });
    };

    let last = store::last_session(&mut *tx, HOME_DOJO_ID).await?;
    let last_ref = last.as_ref().map(|s| LastSession {
        id: &s.id,
        local_date: s.local_date,
        ended_at: s.ended_at,
    });
    let session_id = match session_action(event, at, &state.home_tz, last_ref) {
        SessionAction::Create {
            local_date,
            started_at,
            ended_at,
        } => {
            let new = store::NewSession {
                dojo_id: HOME_DOJO_ID,
                session_type: SessionType::Class,
                local_date,
                source: event.source(),
                started_at,
                ended_at,
            };
            store::insert_session(&mut *tx, &new).await?
        }
        SessionAction::Reopen(sid) => {
            store::set_ended_at(&mut *tx, &sid, None).await?;
            sid
        }
        SessionAction::Close(sid) => {
            store::set_ended_at(&mut *tx, &sid, Some(at)).await?;
            sid
        }
        // Only an open session today is a duplicate: it's `last`.
        SessionAction::Noop => last
            .as_ref()
            .map(|s| s.id.clone())
            .ok_or_else(|| sqlx::Error::Protocol("noop without a session".into()))?,
    };
    sqlx::query("UPDATE checkin_events SET session_id = ? WHERE id = ?")
        .bind(&session_id)
        .bind(&id)
        .execute(&mut *tx)
        .await?;

    let kind = match event {
        CheckinEvent::Arrive | CheckinEvent::Nfc => {
            push::cancel(&mut tx, &session_id).await?;
            ReplyKind::Arrive {
                intention: store::latest_intention(&mut *tx).await?,
            }
        }
        CheckinEvent::Leave => {
            let reminder = push::schedule(&mut tx, &session_id, at).await?;
            ReplyKind::Leave { reminder }
        }
    };
    tx.commit().await?;
    Ok(Reply {
        id,
        session_id: Some(session_id),
        kind,
    })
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
