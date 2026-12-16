//! End-to-end over real TLS with a self-signed rcgen cert in place of ACME.

mod common;

use std::time::Duration;

use common::{Server, TOKEN, connect, start};
use keiko_server::tls::{ACME_TLS_ALPN, AcmeChallenge};
use rustls::crypto::aws_lc_rs;
use sqlx::SqlitePool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Returns (status, body).
async fn post_checkin(s: &Server, token: &str, body: &str) -> (u16, String) {
    let mut stream = connect(s, vec![aws_lc_rs::kx_group::X25519MLKEM768], &[b"http/1.1"])
        .await
        .expect("PQ handshake");
    let req = format!(
        "POST /api/checkin HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\n\
         User-Agent: test\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut resp = String::new();
    stream.read_to_string(&mut resp).await.unwrap();
    let status = resp[9..12].parse().unwrap();
    let body = resp.split_once("\r\n\r\n").unwrap().1.to_string();
    (status, body)
}

async fn count(db: &SqlitePool, table: &str) -> i64 {
    // `table` is a test-local constant, not input.
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT COUNT(*) FROM {table}")))
        .fetch_one(db)
        .await
        .unwrap()
}

/// The failure row is written by the server task; give it a moment.
async fn wait_for_failures(db: &SqlitePool, n: i64) {
    for _ in 0..100 {
        if count(db, "handshake_failures").await >= n {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("expected {n} handshake_failures rows");
}

/// A classical-only client must fail the handshake (on connect or first read).
async fn assert_refused(s: &Server, alpn: &[&[u8]]) {
    let result = match connect(s, vec![aws_lc_rs::kx_group::X25519], alpn).await {
        Err(e) => Err(e),
        Ok(mut stream) => {
            // A server that accepted the handshake would wait for a request: a
            // timeout here means the handshake succeeded.
            let mut buf = [0u8; 1];
            tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buf))
                .await
                .expect("handshake was accepted")
                .map(|_| ())
        }
    };
    assert!(result.is_err(), "classical-only handshake must fail");
}

#[tokio::test]
async fn pq_client_checks_in() {
    let s = start(AcmeChallenge::Disabled).await;
    let (status, body) = post_checkin(
        &s,
        TOKEN,
        r#"{"event":"arrive","device_time":"2026-12-16 18:00"}"#,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["ok"], true);
    assert_eq!(json["kx_group"], "X25519MLKEM768");

    let row: (
        String,
        String,
        String,
        String,
        Option<String>,
        Option<String>,
    ) = sqlx::query_as(
        "SELECT id, event, kx_group, tls_version, device_time, user_agent FROM checkin_events",
    )
    .fetch_one(&s.db)
    .await
    .unwrap();
    assert_eq!(row.0, json["id"].as_str().unwrap());
    assert_eq!(row.1, "arrive");
    assert_eq!(row.2, "X25519MLKEM768");
    assert_eq!(row.3, "TLSv1_3");
    assert_eq!(row.4.as_deref(), Some("2026-12-16 18:00"));
    assert_eq!(row.5.as_deref(), Some("test"));
}

#[tokio::test]
async fn classical_client_is_refused_and_logged() {
    let s = start(AcmeChallenge::Disabled).await;
    assert_refused(&s, &[b"http/1.1"]).await;
    wait_for_failures(&s.db, 1).await;
    let (sni, alpn, groups, error): (Option<String>, Option<String>, Option<String>, String) =
        sqlx::query_as("SELECT sni, alpn, offered_groups, error FROM handshake_failures")
            .fetch_one(&s.db)
            .await
            .unwrap();
    assert_eq!(sni.as_deref(), Some("localhost"));
    assert_eq!(alpn.as_deref(), Some("http/1.1"));
    assert_eq!(groups.as_deref(), Some("X25519"));
    assert!(!error.is_empty());
    assert_eq!(count(&s.db, "checkin_events").await, 0);
}

#[tokio::test]
async fn wrong_token_is_401_and_bad_body_is_400() {
    let s = start(AcmeChallenge::Disabled).await;
    assert_eq!(
        post_checkin(&s, "wrong", r#"{"event":"arrive"}"#).await.0,
        401
    );
    assert_eq!(post_checkin(&s, TOKEN, r#"{"event":"lunch"}"#).await.0, 400);
    assert_eq!(post_checkin(&s, TOKEN, "not json").await.0, 400);
    let long_time = format!(r#"{{"event":"arrive","device_time":"{}"}}"#, "x".repeat(65));
    assert_eq!(post_checkin(&s, TOKEN, &long_time).await.0, 400);
    assert_eq!(
        post_checkin(&s, TOKEN, r#"{"event":"arrive","x":1}"#)
            .await
            .0,
        400
    );
    let huge = format!(r#"{{"event":"arrive","pad":"{}"}}"#, "x".repeat(2000));
    assert_eq!(post_checkin(&s, TOKEN, &huge).await.0, 413);
    assert_eq!(count(&s.db, "checkin_events").await, 0);
}

#[tokio::test]
async fn empty_tcp_probe_is_not_a_failure() {
    let s = start(AcmeChallenge::Disabled).await;
    drop(TcpStream::connect(s.addr).await.unwrap());
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(count(&s.db, "handshake_failures").await, 0);
}

/// With ACME_CHALLENGE_ALLOW_CLASSICAL on, only an exact `acme-tls/1` ALPN gets X25519.
#[tokio::test]
async fn classical_acme_exception_is_narrow() {
    let s = start(AcmeChallenge::AllowClassical).await;
    connect(&s, vec![aws_lc_rs::kx_group::X25519], &[ACME_TLS_ALPN])
        .await
        .expect("acme-tls/1 may use X25519 when the flag is on");

    assert_refused(&s, &[b"http/1.1"]).await;
    assert_refused(&s, &[ACME_TLS_ALPN, b"http/1.1"]).await;
    assert_refused(&s, &[]).await;
    wait_for_failures(&s.db, 3).await;
}

#[tokio::test]
async fn acme_challenge_is_pq_only_by_default() {
    let s = start(AcmeChallenge::PqOnly).await;
    assert_refused(&s, &[ACME_TLS_ALPN]).await;
    connect(
        &s,
        vec![aws_lc_rs::kx_group::X25519MLKEM768],
        &[ACME_TLS_ALPN],
    )
    .await
    .expect("PQ acme-tls/1 handshake");
}
