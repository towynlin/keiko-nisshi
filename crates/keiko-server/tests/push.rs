//! Web push: scheduling from check-ins, sending, and the API. The test server doubles as
//! the push service, so pushes go over PQ-only TLS.

mod common;

use std::sync::{Arc, Mutex};

use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};
use axum::Router;
use axum::body::Bytes;
use axum::extract::Path;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use common::{LOGIN_TOKEN, ORIGIN, Server, TOKEN, request, start_with};
use jiff::{SignedDuration, Timestamp};
use keiko_server::push::{DELAY, pending, send_due};
use keiko_server::tls::AcmeChallenge;
use serde_json::{Value, json};

type Log = Arc<Mutex<Vec<(HeaderMap, usize)>>>;

/// A server whose `/fake-push/{status}` answers with that status and records the request.
async fn server() -> (Server, Log) {
    let log = Log::default();
    let rec = log.clone();
    let route = post(
        move |Path(status): Path<u16>, headers: HeaderMap, body: Bytes| async move {
            rec.lock().unwrap().push((headers, body.len()));
            StatusCode::from_u16(status).unwrap()
        },
    );
    let s = start_with(
        AcmeChallenge::Disabled,
        Router::new().route("/fake-push/{status}", route),
    )
    .await;
    (s, log)
}

/// Subscribes the fake service directly; the API accepts only real ones.
async fn device(s: &Server, status: u16) {
    sqlx::query("INSERT INTO push_subscriptions (endpoint, created_at) VALUES (?, '')")
        .bind(format!(
            "https://localhost:{}/fake-push/{status}",
            s.addr.port()
        ))
        .execute(&s.db)
        .await
        .unwrap();
}

async fn devices(s: &Server) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM push_subscriptions")
        .fetch_one(&s.db)
        .await
        .unwrap()
}

async fn checkin(s: &Server, event: &str) -> Value {
    let head = format!("POST /api/checkin HTTP/1.1\r\nAuthorization: Bearer {TOKEN}");
    let (status, _, body) = request(s, &head, &format!(r#"{{"event":"{event}"}}"#)).await;
    assert_eq!(status, 200, "{body}");
    serde_json::from_str(&body).unwrap()
}

async fn cookie(s: &Server) -> String {
    let (_, headers, _) = request(
        s,
        "POST /login HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded",
        &format!("token={LOGIN_TOKEN}"),
    )
    .await;
    let set = headers
        .lines()
        .find_map(|l| l.strip_prefix("set-cookie: "))
        .unwrap();
    set.split(';').next().unwrap().to_string()
}

async fn api(s: &Server, method: &str, path: &str, cookie: &str, body: &str) -> (u16, Value) {
    let head = format!("{method} {path} HTTP/1.1\r\nOrigin: {ORIGIN}\r\nCookie: {cookie}");
    let (status, _, body) = request(s, &head, body).await;
    (status, serde_json::from_str(&body).unwrap_or(Value::Null))
}

fn after(minutes: i64) -> Timestamp {
    Timestamp::now() + SignedDuration::from_mins(minutes)
}

#[tokio::test]
async fn leave_pushes_once_after_the_delay() {
    let (s, log) = server().await;
    device(&s, 201).await;
    checkin(&s, "arrive").await;
    let left = checkin(&s, "leave").await;
    assert_eq!(left["message"], "Reminder to write in 30 minutes.");
    assert!(pending(&s.db).await.unwrap());

    send_due(&s.db, &s.pusher, after(DELAY.as_mins() - 1), &[])
        .await
        .unwrap();
    assert!(log.lock().unwrap().is_empty(), "too early");
    let c = cookie(&s).await;
    let (_, none) = api(&s, "GET", "/api/push/notice", &c, "").await;
    assert_eq!(none["notice"], Value::Null);

    send_due(&s.db, &s.pusher, after(DELAY.as_mins() + 1), &[])
        .await
        .unwrap();
    assert!(!pending(&s.db).await.unwrap());
    // A late repeat Leave doesn't push again.
    let again = checkin(&s, "leave").await;
    assert_eq!(again["message"], "You already got a reminder to write.");
    send_due(&s.db, &s.pusher, after(DELAY.as_mins() * 2 + 2), &[])
        .await
        .unwrap();

    let (headers, body_len) = {
        let log = log.lock().unwrap();
        assert_eq!(log.len(), 1);
        log[0].clone()
    };
    assert_eq!(body_len, 0, "pushes carry no content");
    assert!(headers.contains_key("ttl"));

    // RFC 8292: a JWT for this push service, signed by the advertised key.
    let auth = headers["authorization"].to_str().unwrap();
    let (jwt, key) = auth
        .strip_prefix("vapid t=")
        .unwrap()
        .split_once(", k=")
        .unwrap();
    assert_eq!(key, s.pusher.public_key());
    let (input, sig) = jwt.rsplit_once('.').unwrap();
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, B64.decode(key).unwrap())
        .verify(input.as_bytes(), &B64.decode(sig).unwrap())
        .unwrap();
    let claims = B64.decode(input.split_once('.').unwrap().1).unwrap();
    let claims: Value = serde_json::from_slice(&claims).unwrap();
    assert_eq!(
        claims["aud"],
        format!("https://localhost:{}", s.addr.port())
    );
    assert_eq!(claims["sub"], ORIGIN);
    let ttl = claims["exp"].as_i64().unwrap() - Timestamp::now().as_second();
    assert!((1..=24 * 3600).contains(&ttl));

    let (status, notice) = api(&s, "GET", "/api/push/notice", &c, "").await;
    assert_eq!(status, 200);
    assert_eq!(notice["notice"], json!({"session_id": left["session_id"]}));
}

#[tokio::test]
async fn no_push_if_back_written_stale_or_unsubscribed() {
    let (s, log) = server().await;
    let due = || after(DELAY.as_mins() + 1);

    let left = checkin(&s, "leave").await;
    assert_eq!(
        left["message"],
        "No reminder: turn on Notifications in the app."
    );
    assert!(!pending(&s.db).await.unwrap(), "no device");

    device(&s, 201).await;
    checkin(&s, "leave").await;
    assert!(pending(&s.db).await.unwrap());
    checkin(&s, "arrive").await;
    assert!(!pending(&s.db).await.unwrap(), "back in the dōjō");

    let left = checkin(&s, "leave").await;
    send_due(&s.db, &s.pusher, after(8 * 60), &[])
        .await
        .unwrap();
    assert!(!pending(&s.db).await.unwrap(), "stale");

    checkin(&s, "leave").await;
    let c = cookie(&s).await;
    let path = format!(
        "/api/sessions/{}/write",
        left["session_id"].as_str().unwrap()
    );
    let (status, _) = api(&s, "POST", &path, &c, r#"{"reflection":"done"}"#).await;
    assert_eq!(status, 200);
    send_due(&s.db, &s.pusher, due(), &[]).await.unwrap();
    assert!(!pending(&s.db).await.unwrap(), "already written");
    let again = checkin(&s, "leave").await;
    assert_eq!(again["message"], "Already written, so no reminder.");
    assert!(!pending(&s.db).await.unwrap());

    assert!(log.lock().unwrap().is_empty());
}

#[tokio::test]
async fn temporary_failure_is_retried_later() {
    let (s, log) = server().await;
    let send = |minutes| send_due(&s.db, &s.pusher, after(minutes), &[]);
    let due = DELAY.as_mins() + 1;

    device(&s, 503).await;
    checkin(&s, "leave").await;
    assert!(!send(due).await.unwrap());
    assert!(pending(&s.db).await.unwrap(), "kept for a later try");

    // One device is enough: retrying would push to it twice.
    device(&s, 201).await;
    assert!(send(due + 1).await.unwrap());
    assert!(!pending(&s.db).await.unwrap());
    assert!(!send(due + 2).await.unwrap());
    assert_eq!(log.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn permanent_failure_is_not_retried() {
    let (s, _) = server().await;
    device(&s, 403).await;
    checkin(&s, "leave").await;
    let due = after(DELAY.as_mins() + 1);
    assert!(!send_due(&s.db, &s.pusher, due, &[]).await.unwrap());
    assert!(!pending(&s.db).await.unwrap());

    // Nothing was delivered, so a repeat Leave schedules again.
    device(&s, 201).await;
    let again = checkin(&s, "leave").await;
    assert_eq!(again["message"], "Reminder to write in 30 minutes.");
    assert!(send_due(&s.db, &s.pusher, due, &[]).await.unwrap());
}

#[tokio::test]
async fn gone_devices_are_forgotten_and_test_reports_counts() {
    let (s, log) = server().await;
    for status in [201, 410, 403] {
        device(&s, status).await;
    }
    let c = cookie(&s).await;
    let (status, body) = api(&s, "POST", "/api/push/test", &c, "").await;
    assert_eq!(status, 200);
    assert_eq!(body, json!({"ok": true, "sent": 1, "total": 3}));
    assert_eq!(log.lock().unwrap().len(), 3);
    assert_eq!(devices(&s).await, 2, "410 removed");
}

#[tokio::test]
async fn subscribe_api() {
    let (s, _) = server().await;
    let c = cookie(&s).await;
    let apple = r#"{"endpoint":"https://web.push.apple.com/abc"}"#;
    for (method, path) in [
        ("GET", "/api/push/key"),
        ("GET", "/api/push/notice"),
        ("POST", "/api/push/subscribe"),
        ("POST", "/api/push/unsubscribe"),
        ("POST", "/api/push/test"),
    ] {
        assert_eq!(api(&s, method, path, "", apple).await.0, 401, "{path}");
    }
    let (_, key) = api(&s, "GET", "/api/push/key", &c, "").await;
    let point = B64.decode(key["key"].as_str().unwrap()).unwrap();
    assert_eq!((point.len(), point[0]), (65, 4));

    for _ in 0..2 {
        assert_eq!(
            api(&s, "POST", "/api/push/subscribe", &c, apple).await.0,
            200
        );
    }
    assert_eq!(devices(&s).await, 1);
    let evil = r#"{"endpoint":"https://evil.example/abc"}"#;
    assert_eq!(
        api(&s, "POST", "/api/push/subscribe", &c, evil).await.0,
        422
    );
    assert_eq!(
        api(&s, "POST", "/api/push/subscribe", &c, "{}").await.0,
        400
    );
    assert_eq!(
        api(&s, "POST", "/api/push/unsubscribe", &c, apple).await.0,
        200
    );
    assert_eq!(devices(&s).await, 0);
}

#[tokio::test]
async fn push_key_survives_restarts() {
    let (s, _) = server().await;
    let config = keiko_server::push::client_config(rustls::RootCertStore::empty());
    let again = keiko_server::push::Pusher::load(&s.db, ORIGIN, config)
        .await
        .unwrap();
    assert_eq!(again.public_key(), s.pusher.public_key());
}
