//! Web push (ADR 0005): one notification per session, `DELAY` after Leave.
//!
//! Pushes are empty. The service worker fetches the session from
//! `GET /api/push/notice` over our own PQ-only TLS, so the push service learns
//! only that a push happened.
//!
//! - `GET /api/push/key` (cookie): the VAPID public key.
//! - `POST /api/push/{subscribe,unsubscribe}` (cookie): `{"endpoint"}`.
//! - `POST /api/push/test` (cookie): push to every device now.
//! - `GET /api/push/notice` (cookie): what the latest push was about.

use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{Request, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use hyper_util::rt::TokioIo;
use jiff::{SignedDuration, Timestamp};
use rustls::ClientConfig;
use rustls::crypto::{CryptoProvider, aws_lc_rs as provider};
use rustls::pki_types::ServerName;
use serde::Deserialize;
use sqlx::{SqliteConnection, SqlitePool};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

use crate::app::AppState;
use crate::auth::ApiUser;
use crate::rfc3339;

/// Leave → push. Equal to the reopen window (DESIGN §5), so a session that gets a
/// push can no longer reopen.
pub const DELAY: SignedDuration = SignedDuration::from_mins(30);
/// A push this late (the server was down) is dropped.
const STALE: SignedDuration = SignedDuration::from_hours(6);
/// `GET /api/push/notice` looks back this far.
const NOTICE_WINDOW: SignedDuration = SignedDuration::from_hours(24);
/// How long the push service keeps a push for an unreachable phone, in seconds.
const TTL_SECS: &str = "43200";
/// VAPID token lifetime (RFC 8292 allows 24 h), and when to sign a new one.
const JWT_LIFETIME: SignedDuration = SignedDuration::from_hours(12);
const JWT_REUSE: SignedDuration = SignedDuration::from_hours(6);
const SEND_TIMEOUT: Duration = Duration::from_secs(15);
/// Waits between attempts within one `send_due`.
pub const RETRY_AFTER: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(10)];
const MAX_BODY_BYTES: usize = 4096;
const MAX_SUBSCRIPTIONS: i64 = 20;

/// Hosts we send to: Apple, Chrome, Firefox. Anything else is refused, so a
/// subscription can't point the server at an arbitrary address.
const PUSH_HOSTS: [&str; 3] = [
    "web.push.apple.com",
    "fcm.googleapis.com",
    "updates.push.services.mozilla.com",
];

/// Prefers `X25519MLKEM768`; classical groups stay on offer because the push service
/// chooses, and a push has no content to harvest (DESIGN §8).
pub fn client_config(roots: rustls::RootCertStore) -> ClientConfig {
    let provider = CryptoProvider {
        kx_groups: vec![
            provider::kx_group::X25519MLKEM768,
            provider::kx_group::X25519,
            provider::kx_group::SECP256R1,
        ],
        ..provider::default_provider()
    };
    let mut config = ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .expect("TLS versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    config
}

/// Signs and sends pushes.
pub struct Pusher {
    key: EcdsaKeyPair,
    /// Our `https://` origin: the VAPID `sub` contact.
    origin: String,
    tls: TlsConnector,
    /// The last token: (audience, signed at, token). Apple asks for at most one new
    /// token an hour.
    token: Mutex<Option<(String, Timestamp, String)>>,
}

/// What `send_all` achieved, in devices.
struct Delivery {
    sent: usize,
    total: usize,
    /// Failed, but may work later.
    retry: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    /// `404`/`410`: the subscription no longer exists.
    Gone,
    /// Network error, `429` or `5xx`: worth retrying.
    Retry,
    Rejected,
}

impl Pusher {
    /// Loads the VAPID key, creating it on first use.
    pub async fn load(
        db: &SqlitePool,
        origin: &str,
        tls: ClientConfig,
    ) -> Result<Self, sqlx::Error> {
        let new =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
                .expect("generate P-256 key");
        sqlx::query("INSERT INTO push_key (id, pkcs8) VALUES (1, ?) ON CONFLICT (id) DO NOTHING")
            .bind(new.as_ref())
            .execute(db)
            .await?;
        let pkcs8: Vec<u8> = sqlx::query_scalar("SELECT pkcs8 FROM push_key WHERE id = 1")
            .fetch_one(db)
            .await?;
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &pkcs8)
            .map_err(|e| sqlx::Error::Decode(format!("push_key: {e}").into()))?;
        Ok(Self {
            key,
            origin: origin.to_owned(),
            tls: TlsConnector::from(Arc::new(tls)),
            token: Mutex::new(None),
        })
    }

    /// The `applicationServerKey`: uncompressed P-256 point, base64url.
    pub fn public_key(&self) -> String {
        B64.encode(self.key.public_key().as_ref())
    }

    /// The RFC 8292 JWT for `audience` (the push service's origin).
    fn token(&self, audience: &str, now: Timestamp) -> String {
        let mut cached = self.token.lock().unwrap();
        if let Some((aud, at, token)) = cached.as_ref()
            && aud == audience
            && now < *at + JWT_REUSE
        {
            return token.clone();
        }
        let claims = serde_json::json!({
            "aud": audience,
            "exp": (now + JWT_LIFETIME).as_second(),
            "sub": self.origin,
        });
        let input = format!(
            "{}.{}",
            B64.encode(r#"{"typ":"JWT","alg":"ES256"}"#),
            B64.encode(claims.to_string())
        );
        let sig = self
            .key
            .sign(&SystemRandom::new(), input.as_bytes())
            .expect("ES256 signature");
        let token = format!("{input}.{}", B64.encode(sig.as_ref()));
        *cached = Some((audience.to_owned(), now, token.clone()));
        token
    }

    /// One empty push to `endpoint`.
    pub async fn send(&self, endpoint: &str) -> Outcome {
        let status = match tokio::time::timeout(SEND_TIMEOUT, self.post(endpoint)).await {
            Ok(Ok(status)) => status,
            // The endpoint is a secret, so log only the error.
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "push failed");
                return Outcome::Retry;
            }
            Err(_) => {
                tracing::warn!("push timed out");
                return Outcome::Retry;
            }
        };
        match status.as_u16() {
            200..=299 => Outcome::Sent,
            404 | 410 => Outcome::Gone,
            429 | 500..=599 => Outcome::Retry,
            _ => Outcome::Rejected,
        }
    }

    async fn post(&self, endpoint: &str) -> io::Result<StatusCode> {
        let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidInput, m.to_owned());
        let uri: Uri = endpoint.parse().map_err(|_| bad("bad endpoint"))?;
        let host = uri.host().ok_or_else(|| bad("no host"))?.to_owned();
        let authority = uri.authority().ok_or_else(|| bad("no authority"))?.clone();
        let path = uri.path_and_query().map_or("/", |p| p.as_str()).to_owned();

        let tcp = TcpStream::connect((host.as_str(), uri.port_u16().unwrap_or(443))).await?;
        let name = ServerName::try_from(host.clone()).map_err(|_| bad("bad host"))?;
        let stream = self.tls.connect(name, tcp).await?;
        let kx_group = stream
            .get_ref()
            .1
            .negotiated_key_exchange_group()
            .map_or("none".into(), |g| format!("{:?}", g.name()));

        let (mut client, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(io::Error::other)?;
        let conn = tokio::spawn(conn);
        let token = self.token(&format!("https://{authority}"), Timestamp::now());
        let request = Request::post(path)
            .header(header::HOST, authority.as_str())
            .header(
                header::AUTHORIZATION,
                format!("vapid t={token}, k={}", self.public_key()),
            )
            .header("TTL", TTL_SECS)
            .header("Urgency", "normal")
            .header(header::CONTENT_LENGTH, "0")
            .body(Body::empty())
            .map_err(io::Error::other)?;
        let response = client.send_request(request).await;
        conn.abort();
        let status = response.map_err(io::Error::other)?.status();
        tracing::info!(host, kx_group, status = status.as_u16(), "push");
        Ok(status)
    }

    /// Pushes to every device, retrying after each of `retries`, and forgets the ones
    /// that are gone.
    async fn send_all(
        &self,
        db: &SqlitePool,
        retries: &[Duration],
    ) -> Result<Delivery, sqlx::Error> {
        let endpoints: Vec<String> = sqlx::query_scalar("SELECT endpoint FROM push_subscriptions")
            .fetch_all(db)
            .await?;
        let mut delivery = Delivery {
            sent: 0,
            total: endpoints.len(),
            retry: 0,
        };
        for endpoint in &endpoints {
            let mut outcome = self.send(endpoint).await;
            for wait in retries {
                if outcome != Outcome::Retry {
                    break;
                }
                tokio::time::sleep(*wait).await;
                outcome = self.send(endpoint).await;
            }
            match outcome {
                Outcome::Sent => delivery.sent += 1,
                Outcome::Gone => unsubscribe_endpoint(db, endpoint).await?,
                Outcome::Retry | Outcome::Rejected => {
                    delivery.retry += usize::from(outcome == Outcome::Retry);
                    tracing::error!(?outcome, "push not delivered")
                }
            }
        }
        Ok(delivery)
    }
}

/// What `schedule` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reminder {
    /// Due `DELAY` after this Leave.
    Scheduled,
    /// This session's push already went out.
    AlreadySent,
    /// The reflection exists, so none is needed.
    AlreadyWritten,
    /// No device is subscribed, so none will come.
    NoDevice,
}

/// Leave: push `DELAY` from `at`, if any device subscribes. A repeat Leave moves an
/// unsent push; a sent one stays sent.
pub async fn schedule(
    conn: &mut SqliteConnection,
    session_id: &str,
    at: Timestamp,
) -> Result<Reminder, sqlx::Error> {
    let subscribed: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM push_subscriptions)")
        .fetch_one(&mut *conn)
        .await?;
    if !subscribed {
        return Ok(Reminder::NoDevice);
    }
    let written: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM entries \
         WHERE session_id = ? AND kind = 'reflection' AND NOT deleted)",
    )
    .bind(session_id)
    .fetch_one(&mut *conn)
    .await?;
    if written {
        return Ok(Reminder::AlreadyWritten);
    }
    let scheduled = sqlx::query(
        "INSERT INTO push_notices (session_id, due_at) \
         VALUES (?, ?) \
         ON CONFLICT (session_id) DO UPDATE SET due_at = excluded.due_at WHERE sent_at IS NULL",
    )
    .bind(session_id)
    .bind(rfc3339(at + DELAY))
    .execute(conn)
    .await?
    .rows_affected();
    Ok(if scheduled > 0 {
        Reminder::Scheduled
    } else {
        Reminder::AlreadySent
    })
}

/// Arrive: back in the dōjō, so drop the session's unsent push.
pub async fn cancel(conn: &mut SqliteConnection, session_id: &str) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM push_notices WHERE session_id = ? AND sent_at IS NULL")
        .bind(session_id)
        .execute(conn)
        .await?;
    Ok(())
}

/// Whether any push is still to be sent. The server must not idle out while one is.
pub async fn pending(db: &SqlitePool) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM push_notices WHERE sent_at IS NULL)")
        .fetch_one(db)
        .await
}

/// Sends the pushes due by `now`, except for sessions already written about or deleted.
/// Each is marked sent first, so it goes out at most once and the service worker can
/// fetch it at once. If a temporary failure kept it from every device, it is unmarked,
/// and a later call tries again until it is `STALE`. If no device can get it at all, it is
/// forgotten, so a later Leave can schedule another. Returns whether any device got a push.
pub async fn send_due(
    db: &SqlitePool,
    pusher: &Pusher,
    now: Timestamp,
    retries: &[Duration],
) -> Result<bool, sqlx::Error> {
    sqlx::query(
        "DELETE FROM push_notices WHERE sent_at IS NULL AND due_at <= ?1 AND (due_at < ?2 \
         OR EXISTS (SELECT 1 FROM entries e WHERE e.session_id = push_notices.session_id \
                    AND e.kind = 'reflection' AND NOT e.deleted) \
         OR EXISTS (SELECT 1 FROM sessions s WHERE s.id = push_notices.session_id AND s.deleted))",
    )
    .bind(rfc3339(now))
    .bind(rfc3339(now - STALE))
    .execute(db)
    .await?;
    let due: Vec<String> = sqlx::query_scalar(
        "UPDATE push_notices SET sent_at = ?1 WHERE sent_at IS NULL AND due_at <= ?1 \
         RETURNING session_id",
    )
    .bind(rfc3339(now))
    .fetch_all(db)
    .await?;
    if due.is_empty() {
        return Ok(false);
    }
    // One push covers them all: the service worker shows the latest.
    let Delivery { sent, total, retry } = pusher.send_all(db, retries).await?;
    tracing::info!(sent, total, retry, "session push");
    if sent == 0 {
        let undo = if retry > 0 {
            "UPDATE push_notices SET sent_at = NULL WHERE session_id = ?"
        } else {
            "DELETE FROM push_notices WHERE session_id = ?"
        };
        for session_id in &due {
            sqlx::query(undo).bind(session_id).execute(db).await?;
        }
    }
    Ok(sent > 0)
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/push/key", get(key))
        .route("/api/push/notice", get(notice))
        .route("/api/push/test", post(test))
        .route(
            "/api/push/subscribe",
            post(subscribe).layer(DefaultBodyLimit::max(MAX_BODY_BYTES)),
        )
        .route(
            "/api/push/unsubscribe",
            post(unsubscribe).layer(DefaultBodyLimit::max(MAX_BODY_BYTES)),
        )
}

fn error(status: StatusCode, msg: &str) -> Response {
    (
        status,
        Json(serde_json::json!({ "ok": false, "error": msg })),
    )
        .into_response()
}

fn internal_error(e: sqlx::Error) -> Response {
    tracing::error!(error = %e, "push query failed");
    error(StatusCode::INTERNAL_SERVER_ERROR, "storage error")
}

fn ok() -> Response {
    Json(serde_json::json!({ "ok": true })).into_response()
}

/// `https://` on the default port of a known push service.
fn allowed(endpoint: &str) -> bool {
    endpoint.parse::<Uri>().is_ok_and(|u| {
        u.scheme_str() == Some("https")
            && u.authority()
                .is_some_and(|a| PUSH_HOSTS.contains(&a.as_str()))
    })
}

async fn key(_: ApiUser, State(state): State<AppState>) -> Response {
    Json(serde_json::json!({ "ok": true, "key": state.pusher.public_key() })).into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EndpointBody {
    endpoint: String,
}

async fn subscribe(_: ApiUser, State(state): State<AppState>, body: Bytes) -> Response {
    let Ok(b) = serde_json::from_slice::<EndpointBody>(&body) else {
        return error(StatusCode::BAD_REQUEST, "bad request");
    };
    if !allowed(&b.endpoint) {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "unknown push service");
    }
    // Newest wins if there are ever too many.
    let result = async {
        let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "INSERT INTO push_subscriptions (endpoint, created_at) VALUES (?, ?) \
             ON CONFLICT (endpoint) DO NOTHING",
        )
        .bind(&b.endpoint)
        .bind(crate::now_rfc3339())
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM push_subscriptions WHERE endpoint NOT IN \
             (SELECT endpoint FROM push_subscriptions ORDER BY created_at DESC, rowid DESC LIMIT ?)",
        )
        .bind(MAX_SUBSCRIPTIONS)
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    }
    .await;
    match result {
        Ok(()) => ok(),
        Err(e) => internal_error(e),
    }
}

async fn unsubscribe_endpoint(db: &SqlitePool, endpoint: &str) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM push_subscriptions WHERE endpoint = ?")
        .bind(endpoint)
        .execute(db)
        .await?;
    Ok(())
}

async fn unsubscribe(_: ApiUser, State(state): State<AppState>, body: Bytes) -> Response {
    let Ok(b) = serde_json::from_slice::<EndpointBody>(&body) else {
        return error(StatusCode::BAD_REQUEST, "bad request");
    };
    match unsubscribe_endpoint(&state.db, &b.endpoint).await {
        Ok(()) => ok(),
        Err(e) => internal_error(e),
    }
}

/// `{"ok": true, "sent", "total"}`: how many devices' push services accepted it.
async fn test(_: ApiUser, State(state): State<AppState>) -> Response {
    match state.pusher.send_all(&state.db, &[]).await {
        Ok(Delivery { sent, total, .. }) => {
            Json(serde_json::json!({ "ok": true, "sent": sent, "total": total })).into_response()
        }
        Err(e) => internal_error(e),
    }
}

/// `{"ok": true, "notice": {"session_id"} | null}`: the latest push of the
/// last day.
async fn notice(_: ApiUser, State(state): State<AppState>) -> Response {
    let row: Result<Option<String>, _> = sqlx::query_scalar(
        "SELECT n.session_id FROM push_notices n \
         JOIN sessions s ON s.id = n.session_id AND NOT s.deleted \
         WHERE n.sent_at > ? ORDER BY n.sent_at DESC, n.due_at DESC LIMIT 1",
    )
    .bind(rfc3339(Timestamp::now() - NOTICE_WINDOW))
    .fetch_optional(&state.db)
    .await;
    match row {
        Ok(row) => {
            let notice = row.map(|session_id| serde_json::json!({ "session_id": session_id }));
            Json(serde_json::json!({ "ok": true, "notice": notice })).into_response()
        }
        Err(e) => internal_error(e),
    }
}

#[cfg(test)]
mod tests {
    use super::allowed;

    #[test]
    fn only_known_push_services() {
        assert!(allowed("https://web.push.apple.com/QOabc"));
        assert!(allowed("https://fcm.googleapis.com/fcm/send/x"));
        for bad in [
            "http://web.push.apple.com/x",
            "https://web.push.apple.com:8443/x",
            "https://user@web.push.apple.com/x",
            "https://web.push.apple.com.evil.example/x",
            "https://localhost/x",
            "https://[::1]/x",
            "",
        ] {
            assert!(!allowed(bad), "{bad}");
        }
    }
}
