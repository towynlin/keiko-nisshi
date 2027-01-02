//! Web push (ADR 0005): one notification per session, `DELAY` after Leave.
//!
//! Pushes are Declarative Web Push: iOS shows them and sets the badge itself, without
//! waking the service worker. Push encryption isn't post-quantum, so every push says the
//! same thing. Tapping one opens `/app/write/latest`, which asks `GET /api/push/notice`
//! for the session over our own PQ-only TLS.
//!
//! - `GET /api/push/key` (cookie): the VAPID public key.
//! - `POST /api/push/subscribe` (cookie): `{"endpoint", "keys": {"p256dh", "auth"}}`.
//! - `POST /api/push/unsubscribe` (cookie): `{"endpoint"}`.
//! - `POST /api/push/test` (cookie): push to every device now.
//! - `GET /api/push/notice` (cookie): the session of the latest reminder, and whether
//!   it's still waiting to be written.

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
use crate::push_crypto::{encrypt, valid_keys};
use crate::rfc3339;

/// Leave → push. Equal to the reopen window (DESIGN §5), so a session that gets a
/// push can no longer reopen.
pub const DELAY: SignedDuration = SignedDuration::from_mins(30);
/// A push this late (the server was down) is dropped.
const STALE: SignedDuration = SignedDuration::from_hours(6);
/// How long the push service keeps a push for an unreachable phone, in seconds.
const TTL_SECS: &str = "43200";
/// How long after a reminder the app still opens on its session.
const WAITING: SignedDuration = SignedDuration::from_hours(12);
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
/// chooses, and a push has nothing private to harvest (DESIGN §8).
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

/// What a push says. Fixed text only: never anything about a session.
#[derive(Debug, Clone, Copy)]
enum Message {
    Reminder,
    Test,
}

impl Message {
    /// The Declarative Web Push JSON. `app_badge` goes beside `notification`, where
    /// WebKit reads it. The app clears the badge when opened (`boot.js`). No `mutable`:
    /// that would wake the service worker first.
    fn payload(self, origin: &str) -> String {
        let (body, path) = match self {
            Message::Reminder => ("How did class go?", "/app/write/latest"),
            Message::Test => ("Notifications work.", "/app/"),
        };
        serde_json::json!({
            "web_push": 8030,
            "notification": {
                "title": "稽古日誌",
                "body": body,
                "navigate": format!("{origin}{path}"),
            },
            "app_badge": "1",
        })
        .to_string()
    }
}

/// One device's push subscription.
#[derive(sqlx::FromRow)]
struct Subscription {
    endpoint: String,
    p256dh: Vec<u8>,
    auth: Vec<u8>,
}

/// Signs, encrypts and sends pushes.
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

    /// One push of `payload` to `device`.
    async fn send(&self, device: &Subscription, payload: &str) -> Outcome {
        let Ok(body) = encrypt(&device.p256dh, &device.auth, payload.as_bytes()) else {
            tracing::error!("push encryption failed");
            return Outcome::Rejected;
        };
        let post = self.post(&device.endpoint, body);
        let status = match tokio::time::timeout(SEND_TIMEOUT, post).await {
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

    async fn post(&self, endpoint: &str, body: Vec<u8>) -> io::Result<StatusCode> {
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
            .header(header::CONTENT_ENCODING, "aes128gcm")
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .body(Body::from(body))
            .map_err(io::Error::other)?;
        let response = client.send_request(request).await;
        conn.abort();
        let status = response.map_err(io::Error::other)?.status();
        tracing::info!(host, kx_group, status = status.as_u16(), "push");
        Ok(status)
    }

    /// Pushes `message` to every device, retrying after each of `retries`, and forgets the ones
    /// that are gone.
    async fn send_all(
        &self,
        db: &SqlitePool,
        message: Message,
        retries: &[Duration],
    ) -> Result<Delivery, sqlx::Error> {
        let devices: Vec<Subscription> =
            sqlx::query_as("SELECT endpoint, p256dh, auth FROM push_subscriptions")
                .fetch_all(db)
                .await?;
        let payload = message.payload(&self.origin);
        let mut delivery = Delivery {
            sent: 0,
            total: devices.len(),
            retry: 0,
        };
        for device in &devices {
            let mut outcome = self.send(device, &payload).await;
            for wait in retries {
                if outcome != Outcome::Retry {
                    break;
                }
                tokio::time::sleep(*wait).await;
                outcome = self.send(device, &payload).await;
            }
            match outcome {
                Outcome::Sent => delivery.sent += 1,
                Outcome::Gone => unsubscribe_endpoint(db, &device.endpoint).await?,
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
/// Each is marked sent first, so it goes out at most once and a tap finds its
/// session at once. If a temporary failure kept it from every device, it is unmarked,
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
    // One push covers them all: a tap opens the latest.
    let Delivery { sent, total, retry } = pusher.send_all(db, Message::Reminder, retries).await?;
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SubscribeBody {
    endpoint: String,
    keys: Keys,
}

/// Base64url, as in `PushSubscription.toJSON()`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Keys {
    p256dh: String,
    auth: String,
}

async fn subscribe(_: ApiUser, State(state): State<AppState>, body: Bytes) -> Response {
    let Ok(b) = serde_json::from_slice::<SubscribeBody>(&body) else {
        return error(StatusCode::BAD_REQUEST, "bad request");
    };
    if !allowed(&b.endpoint) {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "unknown push service");
    }
    let (Ok(p256dh), Ok(auth)) = (B64.decode(&b.keys.p256dh), B64.decode(&b.keys.auth)) else {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "bad keys");
    };
    if !valid_keys(&p256dh, &auth) {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "bad keys");
    }
    // Newest wins if there are ever too many.
    let result = async {
        let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "INSERT INTO push_subscriptions (endpoint, p256dh, auth, created_at) \
             VALUES (?, ?, ?, ?) ON CONFLICT (endpoint) DO UPDATE \
             SET p256dh = excluded.p256dh, auth = excluded.auth",
        )
        .bind(&b.endpoint)
        .bind(&p256dh)
        .bind(&auth)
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
    match state.pusher.send_all(&state.db, Message::Test, &[]).await {
        Ok(Delivery { sent, total, .. }) => {
            Json(serde_json::json!({ "ok": true, "sent": sent, "total": total })).into_response()
        }
        Err(e) => internal_error(e),
    }
}

/// `{"ok": true, "notice": {"session_id", "waiting"} | null}`: the latest reminder sent.
/// It's `waiting` while recent and unwritten, and then the app opens on it.
async fn notice(_: ApiUser, State(state): State<AppState>) -> Response {
    let row: Result<Option<(String, bool)>, _> = sqlx::query_as(
        "SELECT n.session_id, n.sent_at > ?1 AND NOT EXISTS (SELECT 1 FROM entries e \
             WHERE e.session_id = n.session_id AND e.kind = 'reflection' AND NOT e.deleted) \
         FROM push_notices n \
         JOIN sessions s ON s.id = n.session_id AND NOT s.deleted \
         WHERE n.sent_at IS NOT NULL ORDER BY n.sent_at DESC, n.due_at DESC LIMIT 1",
    )
    .bind(rfc3339(Timestamp::now() - WAITING))
    .fetch_optional(&state.db)
    .await;
    match row {
        Ok(row) => {
            tracing::info!(waiting = row.as_ref().map(|r| r.1), "push notice");
            let notice = row.map(
                |(session_id, waiting)| serde_json::json!({ "session_id": session_id, "waiting": waiting }),
            );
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
