//! Home page and manual log over PQ TLS.

mod common;

use axum::Router;
use common::{LOGIN_TOKEN, ORIGIN, Server, request, start_with_count};
use keiko_server::tls::AcmeChallenge;
use keiko_server::web::home::CountConfig;

async fn start(count: CountConfig) -> Server {
    start_with_count(AcmeChallenge::Disabled, Router::new(), count).await
}

fn header<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

/// Logs in and returns the cookie pair `name=value`.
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
    let set = header(&headers, "set-cookie").unwrap();
    set.split(';').next().unwrap().to_string()
}

async fn log(s: &Server, cookie: Option<&str>, body: &str) -> (u16, String, String) {
    let cookie = cookie
        .map(|c| format!("\r\nCookie: {c}"))
        .unwrap_or_default();
    request(
        s,
        &format!(
            "POST /log HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\nOrigin: {ORIGIN}{cookie}"
        ),
        body,
    )
    .await
}

async fn sessions(s: &Server) -> Vec<(String, String, String, String)> {
    sqlx::query_as("SELECT id, local_date, source, type FROM sessions WHERE dojo_id = 'home'")
        .fetch_all(&s.db)
        .await
        .unwrap()
}

#[tokio::test]
async fn unauthenticated_redirects_to_login() {
    let s = start(CountConfig::default()).await;
    let (status, headers, _) = request(&s, "GET / HTTP/1.1", "").await;
    assert_eq!(status, 303);
    assert_eq!(header(&headers, "location"), Some("/login"));
    let (status, headers, _) = log(&s, None, "date=2026-01-01&count=1").await;
    assert_eq!(status, 303);
    assert_eq!(header(&headers, "location"), Some("/login"));
    assert!(sessions(&s).await.is_empty());
}

#[tokio::test]
async fn manual_log_adds_sessions_and_page_shows_them() {
    let s = start(CountConfig::parse(Some("2026-01-01"), Some("50"), Some("300")).unwrap()).await;
    let c = cookie(&s).await;

    let (status, headers, _) = log(&s, Some(&c), "date=2026-02-03&count=2").await;
    assert_eq!(status, 303);
    assert_eq!(header(&headers, "location"), Some("/"));
    let (status, _, _) = log(&s, Some(&c), "date=2025-12-31&count=1").await;
    assert_eq!(status, 303);
    let rows = sessions(&s).await;
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|r| r.2 == "manual" && r.3 == "class"));

    let (status, headers, body) = request(&s, &format!("GET / HTTP/1.1\r\nCookie: {c}"), "").await;
    assert_eq!(status, 200);
    assert_eq!(
        header(&headers, "content-security-policy"),
        Some("default-src 'self'")
    );
    // One distinct day since 2026-01-01, plus the offset.
    assert!(body.contains("51 / 300 days"), "{body}");
    assert!(body.contains("1 class · 0 seminar · 0 visit · 50 before the app"));
    for (id, ..) in &rows {
        assert!(body.contains(&format!("href=\"/write/{id}\"")));
    }
    assert!(!body.contains("<script"));
    assert!(!body.contains("style="));
}

#[tokio::test]
async fn bad_log_input_is_rejected() {
    let s = start(CountConfig::default()).await;
    let c = cookie(&s).await;
    for body in [
        "date=2026-02-30&count=1",
        "date=02/03/2026&count=1",
        "date=2999-01-01&count=1",
        "date=2026-02-03&count=0",
        "date=2026-02-03&count=11",
        "date=2026-02-03&count=abc",
    ] {
        let (status, _, page) = log(&s, Some(&c), body).await;
        assert_eq!(status, 400, "{body}");
        assert!(page.contains("role=\"alert\""));
    }
    assert!(sessions(&s).await.is_empty());
}

#[tokio::test]
async fn raw_total_and_escaped_intention() {
    let s = start(CountConfig::default()).await;
    let c = cookie(&s).await;
    for d in ["2020-05-01", "2020-05-01", "2024-07-08"] {
        assert_eq!(log(&s, Some(&c), &format!("date={d}&count=1")).await.0, 303);
    }
    sqlx::query(
        "INSERT INTO entries (id, kind, body, created_at, updated_at) \
         VALUES ('e1', 'intention', '<script>alert(1)</script> & relax', \
         '2026-01-01T00:00:00.000Z', '2026-01-01T00:00:00.000Z')",
    )
    .execute(&s.db)
    .await
    .unwrap();
    let (status, _, body) = request(&s, &format!("GET / HTTP/1.1\r\nCookie: {c}"), "").await;
    assert_eq!(status, 200);
    assert!(body.contains("2 days logged"), "{body}");
    assert!(!body.contains("before the app"));
    assert!(!body.contains("<td>yes</td>"));

    let id = &sessions(&s).await[0].0;
    sqlx::query(
        "INSERT INTO entries (id, session_id, kind, body, created_at, updated_at) \
         VALUES ('e2', ?, 'reflection', 'ok', '2026-01-01T00:00:00.000Z', '2026-01-01T00:00:00.000Z')",
    )
    .bind(id)
    .execute(&s.db)
    .await
    .unwrap();
    let (_, _, body) = request(&s, &format!("GET / HTTP/1.1\r\nCookie: {c}"), "").await;
    assert_eq!(body.matches("<td>yes</td>").count(), 1);
    assert!(body.contains("&lt;script&gt;alert(1)&lt;/script&gt; &amp; relax"));
    assert!(!body.contains("<script>"));
}
