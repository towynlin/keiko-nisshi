//! Web auth end to end over PQ TLS: login, cookie sessions, signed links, CSRF.

mod common;

use axum::Router;
use axum::routing::get;
use common::{LINK_KEY, LOGIN_TOKEN, ORIGIN, Server, TOKEN, request, start_with};
use jiff::{SignedDuration, Timestamp};
use keiko_server::app::AppState;
use keiko_server::auth::{LinkKey, SessionAccess, link_query, sign_link};
use keiko_server::tls::AcmeChallenge;

async fn start() -> Server {
    let extra: Router<AppState> = Router::new().route(
        "/test/{session_id}",
        get(|a: SessionAccess| async move { a.session_id }),
    );
    start_with(AcmeChallenge::Disabled, extra).await
}

fn header<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

async fn login(s: &Server, token: &str, origin: Option<&str>) -> (u16, String, String) {
    let origin = origin
        .map(|o| format!("\r\nOrigin: {o}"))
        .unwrap_or_default();
    request(
        s,
        &format!("POST /login HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded{origin}"),
        &format!("token={token}"),
    )
    .await
}

/// Logs in and returns the cookie pair `name=value`.
async fn cookie(s: &Server) -> String {
    let (status, headers, _) = login(s, LOGIN_TOKEN, Some(ORIGIN)).await;
    assert_eq!(status, 303);
    let set = header(&headers, "set-cookie").unwrap();
    set.split(';').next().unwrap().to_string()
}

async fn get_with_cookie(s: &Server, path: &str, cookie: &str) -> (u16, String, String) {
    request(s, &format!("GET {path} HTTP/1.1\r\nCookie: {cookie}"), "").await
}

#[tokio::test]
async fn login_sets_strict_cookie_and_grants_access() {
    let s = start().await;
    let (status, headers, _) = login(&s, LOGIN_TOKEN, Some(ORIGIN)).await;
    assert_eq!(status, 303);
    assert_eq!(header(&headers, "location"), Some("/app/"));
    let set = header(&headers, "set-cookie").unwrap();
    let (pair, flags) = set.split_once("; ").unwrap();
    let value = pair.strip_prefix("__Host-keiko_session=").unwrap();
    assert_eq!(value.len(), 64);
    assert!(value.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(
        flags,
        "Max-Age=2592000; Path=/; Secure; HttpOnly; SameSite=Strict"
    );

    // Only the hash is stored.
    let stored: String = sqlx::query_scalar("SELECT id_sha256 FROM web_sessions")
        .fetch_one(&s.db)
        .await
        .unwrap();
    assert_ne!(stored, value);
    assert_eq!(
        stored,
        hex::encode(keiko_server::auth::sha256(value.as_bytes()))
    );

    let (status, headers, body) = get_with_cookie(&s, "/passkeys", pair).await;
    assert_eq!(status, 200);
    assert!(body.contains("Register a passkey"));
    assert_eq!(
        header(&headers, "content-security-policy"),
        Some("default-src 'self'")
    );
    assert_eq!(header(&headers, "x-content-type-options"), Some("nosniff"));
}

#[tokio::test]
async fn login_page_and_no_cookie_redirect() {
    let s = start().await;
    let (status, headers, body) = request(&s, "GET /login HTTP/1.1", "").await;
    assert_eq!(status, 200);
    assert!(body.contains("type=\"password\""));
    assert_eq!(
        header(&headers, "content-security-policy"),
        Some("default-src 'self'")
    );
    let (status, headers, _) = request(&s, "GET /passkeys HTTP/1.1", "").await;
    assert_eq!(status, 303);
    assert_eq!(header(&headers, "location"), Some("/login"));
    let (status, _, _) = get_with_cookie(&s, "/passkeys", "__Host-keiko_session=00").await;
    assert_eq!(status, 303);
}

#[tokio::test]
async fn root_redirects_to_app() {
    let s = start().await;
    let c = cookie(&s).await;
    for cookie in ["", c.as_str()] {
        let (status, headers, _) = get_with_cookie(&s, "/", cookie).await;
        assert_eq!(status, 303);
        assert_eq!(header(&headers, "location"), Some("/app/"));
    }
    // The server-rendered log form and write page are gone.
    let head = format!(
        "POST /log HTTP/1.1\r\nCookie: {c}\r\nOrigin: {ORIGIN}\r\n\
         Content-Type: application/x-www-form-urlencoded"
    );
    assert_eq!(request(&s, &head, "date=2026-12-01&count=1").await.0, 404);
    assert_eq!(get_with_cookie(&s, "/write/x", &c).await.0, 404);
}

#[tokio::test]
async fn wrong_token_and_ingest_token_get_401() {
    let s = start().await;
    assert_eq!(login(&s, "wrong", None).await.0, 401);
    assert_eq!(login(&s, TOKEN, None).await.0, 401);
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM web_sessions")
        .fetch_one(&s.db)
        .await
        .unwrap();
    assert_eq!(rows, 0);
}

#[tokio::test]
async fn login_token_is_refused_by_checkin() {
    let s = start().await;
    let (status, _, _) = request(
        &s,
        &format!(
            "POST /api/checkin HTTP/1.1\r\nAuthorization: Bearer {LOGIN_TOKEN}\r\n\
             Content-Type: application/json"
        ),
        r#"{"event":"manual"}"#,
    )
    .await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn cookie_refused_after_logout() {
    let s = start().await;
    let c = cookie(&s).await;
    assert_eq!(get_with_cookie(&s, "/passkeys", &c).await.0, 200);
    let (status, headers, _) = request(
        &s,
        &format!("POST /logout HTTP/1.1\r\nCookie: {c}\r\nOrigin: {ORIGIN}"),
        "",
    )
    .await;
    assert_eq!(status, 303);
    assert!(
        header(&headers, "set-cookie")
            .unwrap()
            .contains("Max-Age=0")
    );
    assert_eq!(get_with_cookie(&s, "/passkeys", &c).await.0, 303);
}

#[tokio::test]
async fn cookie_refused_after_expiry() {
    let s = start().await;
    let c = cookie(&s).await;
    sqlx::query("UPDATE web_sessions SET expires_at = '2000-01-01T00:00:00.000Z'")
        .execute(&s.db)
        .await
        .unwrap();
    assert_eq!(get_with_cookie(&s, "/passkeys", &c).await.0, 303);
}

#[tokio::test]
async fn cross_origin_post_is_403() {
    let s = start().await;
    let (status, headers, _) = login(&s, LOGIN_TOKEN, Some("https://evil.example")).await;
    assert_eq!(status, 403);
    assert!(header(&headers, "set-cookie").is_none());
    assert_eq!(login(&s, LOGIN_TOKEN, Some("null")).await.0, 403);
    let c = cookie(&s).await;
    let (status, _, _) = request(
        &s,
        &format!("POST /logout HTTP/1.1\r\nCookie: {c}\r\nOrigin: http://localhost"),
        "",
    )
    .await;
    assert_eq!(status, 403);
    assert_eq!(get_with_cookie(&s, "/passkeys", &c).await.0, 200);
    // No Origin header: allowed (SameSite=Strict still applies).
    assert_eq!(login(&s, LOGIN_TOKEN, None).await.0, 303);
}

#[tokio::test]
async fn signed_link_grants_only_its_session() {
    let s = start().await;
    let key = LinkKey::new(*LINK_KEY);
    let q = link_query(&key, "s1");

    let (status, headers, body) = request(&s, &format!("GET /test/s1?{q} HTTP/1.1"), "").await;
    assert_eq!(status, 200);
    assert_eq!(body, "s1");
    assert!(header(&headers, "set-cookie").is_none());

    // Other session.
    assert_eq!(
        request(&s, &format!("GET /test/s2?{q} HTTP/1.1"), "")
            .await
            .0,
        403
    );
    // Tampered expiry and signature.
    let exp = (Timestamp::now() + SignedDuration::from_hours(24)).as_second();
    let sig = sign_link(&key, "s1", exp);
    let path = format!("GET /test/s1?exp={}&sig={sig} HTTP/1.1", exp + 1);
    assert_eq!(request(&s, &path, "").await.0, 403);
    let mut bad = sig.into_bytes();
    bad[0] = if bad[0] == b'0' { b'1' } else { b'0' };
    let path = format!(
        "GET /test/s1?exp={exp}&sig={} HTTP/1.1",
        String::from_utf8(bad).unwrap()
    );
    assert_eq!(request(&s, &path, "").await.0, 403);
    // Expired.
    let past = Timestamp::now().as_second() - 60;
    let path = format!(
        "GET /test/s1?exp={past}&sig={} HTTP/1.1",
        sign_link(&key, "s1", past)
    );
    assert_eq!(request(&s, &path, "").await.0, 403);
    // No link, no cookie: login. A cookie works for any session.
    assert_eq!(request(&s, "GET /test/s2 HTTP/1.1", "").await.0, 303);
    let c = cookie(&s).await;
    assert_eq!(get_with_cookie(&s, "/test/s2", &c).await.0, 200);
}
