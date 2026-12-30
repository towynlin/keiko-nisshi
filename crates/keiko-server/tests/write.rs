//! The Leave write link and the write API over PQ TLS.

mod common;

use common::{LOGIN_TOKEN, ORIGIN, Server, TOKEN, request, start};
use keiko_server::tls::AcmeChallenge;
use serde_json::{Value, json};

async fn checkin(s: &Server, event: &str) -> Value {
    let head = format!(
        "POST /api/checkin HTTP/1.1\r\nAuthorization: Bearer {TOKEN}\r\n\
         Content-Type: application/json"
    );
    let (status, _, body) = request(s, &head, &format!(r#"{{"event":"{event}"}}"#)).await;
    assert_eq!(status, 200, "{body}");
    serde_json::from_str(&body).unwrap()
}

/// Leave; returns the response and the link's query (`exp=…&sig=…`).
async fn leave(s: &Server) -> (Value, String) {
    let json = checkin(s, "leave").await;
    let url = json["write_url"].as_str().unwrap().to_owned();
    let sid = json["session_id"].as_str().unwrap();
    let rest = url
        .as_str()
        .strip_prefix(&format!("{ORIGIN}/app/write/{sid}?"))
        .unwrap_or_else(|| panic!("{url}"));
    let (exp, sig) = rest.split_once('&').unwrap();
    assert!(exp.strip_prefix("exp=").unwrap().parse::<i64>().is_ok());
    let sig = sig.strip_prefix("sig=").unwrap();
    assert_eq!(sig.len(), 64);
    let rest = rest.to_string();
    (json, rest)
}

fn api(sid: &Value, query: &str) -> String {
    let sid = sid.as_str().unwrap();
    if query.is_empty() {
        format!("/api/sessions/{sid}/write")
    } else {
        format!("/api/sessions/{sid}/write?{query}")
    }
}

async fn get(s: &Server, path: &str, cookie: &str) -> (u16, String, Value) {
    let cookie = if cookie.is_empty() {
        String::new()
    } else {
        format!("\r\nCookie: {cookie}")
    };
    let (status, headers, body) = request(s, &format!("GET {path} HTTP/1.1{cookie}"), "").await;
    (
        status,
        headers,
        serde_json::from_str(&body).unwrap_or(Value::Null),
    )
}

async fn post(s: &Server, path: &str, body: &str) -> (u16, Value) {
    let head =
        format!("POST {path} HTTP/1.1\r\nOrigin: {ORIGIN}\r\nContent-Type: application/json");
    let (status, _, body) = request(s, &head, body).await;
    (status, serde_json::from_str(&body).unwrap_or(Value::Null))
}

async fn cookie(s: &Server) -> String {
    let (status, headers, _) = request(
        s,
        &format!(
            "POST /login HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\nOrigin: {ORIGIN}"
        ),
        &format!("token={LOGIN_TOKEN}"),
    )
    .await;
    assert_eq!(status, 303);
    let set = headers
        .lines()
        .find_map(|l| l.strip_prefix("set-cookie: "))
        .unwrap();
    set.split(';').next().unwrap().to_string()
}

/// (kind, body, deleted) of every entry, by kind.
async fn entries(s: &Server) -> Vec<(String, String, bool)> {
    sqlx::query_as("SELECT kind, body, deleted FROM entries ORDER BY kind")
        .fetch_all(&s.db)
        .await
        .unwrap()
}

#[tokio::test]
async fn signed_link_reads_and_saves_without_cookie() {
    let s = start(AcmeChallenge::Disabled).await;
    let (json, q) = leave(&s).await;
    let sid = &json["session_id"];
    let (status, headers, page) = get(&s, &api(sid, &q), "").await;
    assert_eq!(status, 200, "{page}");
    assert!(!headers.to_ascii_lowercase().contains("set-cookie"));
    assert_eq!(page["dojo"], "Test Dōjō");
    assert_eq!(page["session_type"], "class");
    assert_eq!(page["reflection"], "");

    let body = json!({"reflection": " Kept my center ", "intention": "Breathe"}).to_string();
    let (status, resp) = post(&s, &api(sid, &q), &body).await;
    assert_eq!(status, 200);
    assert_eq!(resp["ok"], true);
    assert_eq!(
        entries(&s).await,
        vec![
            ("intention".into(), "Breathe".into(), false),
            ("reflection".into(), "Kept my center".into(), false),
        ]
    );
    let (_, _, page) = get(&s, &api(sid, &q), "").await;
    assert_eq!(page["reflection"], "Kept my center");
    assert_eq!(page["intention"], "Breathe");

    // The next Arrive returns the new intention.
    sqlx::query("UPDATE sessions SET local_date = '2000-01-01'")
        .execute(&s.db)
        .await
        .unwrap();
    assert_eq!(checkin(&s, "arrive").await["intention"], "Breathe");
}

#[tokio::test]
async fn link_grants_only_its_session() {
    let s = start(AcmeChallenge::Disabled).await;
    let (first, q) = leave(&s).await;
    sqlx::query("UPDATE sessions SET local_date = '2000-01-01'")
        .execute(&s.db)
        .await
        .unwrap();
    let second = checkin(&s, "leave").await;
    assert_ne!(second["session_id"], first["session_id"]);
    let other = api(&second["session_id"], &q);
    assert_eq!(get(&s, &other, "").await.0, 403);
    assert_eq!(post(&s, &other, r#"{"reflection":"x"}"#).await.0, 403);
    // No link, no cookie: 401, and the link opens no other API.
    assert_eq!(get(&s, &api(&first["session_id"], ""), "").await.0, 401);
    assert_eq!(get(&s, &format!("/api/me?{q}"), "").await.0, 401);
    assert_eq!(get(&s, &format!("/api/progress?{q}"), "").await.0, 401);
    assert!(entries(&s).await.is_empty());
}

#[tokio::test]
async fn cookie_works() {
    let s = start(AcmeChallenge::Disabled).await;
    let (json, _) = leave(&s).await;
    let c = cookie(&s).await;
    let (status, _, page) = get(&s, &api(&json["session_id"], ""), &c).await;
    assert_eq!(status, 200);
    assert_eq!(page["session_id"], json["session_id"]);
}

#[tokio::test]
async fn instructor_is_set_and_cleared() {
    let s = start(AcmeChallenge::Disabled).await;
    let (json, q) = leave(&s).await;
    let path = api(&json["session_id"], &q);
    assert_eq!(get(&s, &path, "").await.2["instructor"], "");
    for (body, want) in [
        (r#"{"instructor":" Tanaka sensei "}"#, "Tanaka sensei"),
        (r#"{"instructor":""}"#, ""),
    ] {
        assert_eq!(post(&s, &path, body).await.0, 200);
        assert_eq!(get(&s, &path, "").await.2["instructor"], want, "{body}");
    }
    let stored: Option<String> = sqlx::query_scalar("SELECT instructor FROM sessions")
        .fetch_one(&s.db)
        .await
        .unwrap();
    assert_eq!(stored, None);
}

#[tokio::test]
async fn saving_twice_updates_rows_and_empty_deletes() {
    let s = start(AcmeChallenge::Disabled).await;
    let (json, q) = leave(&s).await;
    let path = api(&json["session_id"], &q);
    post(&s, &path, r#"{"reflection":"one","intention":"a"}"#).await;
    let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM entries ORDER BY kind")
        .fetch_all(&s.db)
        .await
        .unwrap();
    assert_eq!(
        post(&s, &path, r#"{"reflection":"two","intention":"b"}"#)
            .await
            .0,
        200
    );
    let after: Vec<(String, String)> = sqlx::query_as("SELECT id, body FROM entries ORDER BY kind")
        .fetch_all(&s.db)
        .await
        .unwrap();
    assert_eq!(
        after,
        vec![(ids[0].clone(), "b".into()), (ids[1].clone(), "two".into())]
    );
    post(&s, &path, r#"{"reflection":"two","intention":" "}"#).await;
    let rows = entries(&s).await;
    assert!(rows[0].2, "intention deleted");
    assert!(!rows[1].2);
}

#[tokio::test]
async fn bad_bodies() {
    let s = start(AcmeChallenge::Disabled).await;
    let (json, q) = leave(&s).await;
    let path = api(&json["session_id"], &q);
    assert_eq!(post(&s, &path, "reflection=x").await.0, 400);
    assert_eq!(post(&s, &path, r#"{"other":"x"}"#).await.0, 400);
    let big = "a".repeat(16 * 1024 + 1);
    let body = json!({ "reflection": big }).to_string();
    assert_eq!(post(&s, &path, &body).await.0, 413);
    let ok = json!({ "reflection": "a".repeat(16 * 1024) }).to_string();
    assert_eq!(post(&s, &path, &ok).await.0, 200);
    // Cross-origin writes are refused.
    let head = format!(
        "POST {path} HTTP/1.1\r\nOrigin: https://evil.example\r\nContent-Type: application/json"
    );
    assert_eq!(request(&s, &head, "{}").await.0, 403);
}

#[tokio::test]
async fn unknown_session_is_404() {
    let s = start(AcmeChallenge::Disabled).await;
    let key = keiko_server::auth::LinkKey::new(*common::LINK_KEY);
    let q = keiko_server::auth::link_query(&key, "nope");
    assert_eq!(
        get(&s, &format!("/api/sessions/nope/write?{q}"), "")
            .await
            .0,
        404
    );
}
