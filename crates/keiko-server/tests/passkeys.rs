//! Passkey ceremonies end to end over PQ TLS, with a software authenticator.

mod common;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use common::authenticator::{Authenticator, ES256, ML_DSA_65};
use common::{LOGIN_TOKEN, ORIGIN, Server, request, start};
use keiko_server::tls::AcmeChallenge;
use serde_json::{Value, json};

fn header<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

fn cookie_of(headers: &str) -> String {
    let set = header(headers, "set-cookie").expect("set-cookie");
    set.split(';').next().unwrap().to_string()
}

async fn token_login(s: &Server) -> String {
    let (status, headers, _) = request(
        s,
        &format!(
            "POST /login HTTP/1.1\r\nOrigin: {ORIGIN}\r\nContent-Type: application/x-www-form-urlencoded"
        ),
        &format!("token={LOGIN_TOKEN}"),
    )
    .await;
    assert_eq!(status, 303);
    cookie_of(&headers)
}

async fn post_json(
    s: &Server,
    path: &str,
    cookie: Option<&str>,
    body: &Value,
) -> (u16, String, Value) {
    let cookie = cookie
        .map(|c| format!("\r\nCookie: {c}"))
        .unwrap_or_default();
    let (status, headers, body) = request(
        s,
        &format!(
            "POST {path} HTTP/1.1\r\nOrigin: {ORIGIN}\r\nContent-Type: application/json{cookie}"
        ),
        &body.to_string(),
    )
    .await;
    (
        status,
        headers,
        serde_json::from_str(&body).unwrap_or(Value::Null),
    )
}

fn challenge(v: &Value) -> Vec<u8> {
    B64.decode(v["challenge"].as_str().unwrap()).unwrap()
}

async fn register(s: &Server, cookie: &str, a: &Authenticator) -> (u16, Value) {
    let (status, _, opts) =
        post_json(s, "/api/passkeys/register/start", Some(cookie), &json!({})).await;
    assert_eq!(status, 200);
    let (cd, att) = a.register(&challenge(&opts), ORIGIN);
    let finish = json!({
        "name": "Test key",
        "clientDataJSON": B64.encode(cd),
        "attestationObject": B64.encode(att),
    });
    let (status, _, body) =
        post_json(s, "/api/passkeys/register/finish", Some(cookie), &finish).await;
    (status, body)
}

fn login_body(a: &mut Authenticator, challenge: &[u8]) -> Value {
    let (cd, ad, sig) = a.assert(challenge, ORIGIN);
    json!({
        "id": B64.encode(&a.credential_id),
        "clientDataJSON": B64.encode(cd),
        "authenticatorData": B64.encode(ad),
        "signature": B64.encode(sig),
    })
}

async fn login_start(s: &Server) -> Vec<u8> {
    let (status, _, opts) = post_json(s, "/api/passkeys/login/start", None, &json!({})).await;
    assert_eq!(status, 200);
    assert_eq!(opts["rpId"], "localhost");
    assert_eq!(opts["userVerification"], "required");
    challenge(&opts)
}

#[tokio::test]
async fn register_login_replay_and_delete() {
    let s = start(AcmeChallenge::Disabled).await;
    let cookie = token_login(&s).await;

    // Registration needs a session.
    let (status, headers, _) =
        post_json(&s, "/api/passkeys/register/start", None, &json!({})).await;
    assert_eq!(status, 303);
    assert_eq!(header(&headers, "location"), Some("/login"));

    // Strict mode offers only ML-DSA.
    let (_, _, opts) = post_json(
        &s,
        "/api/passkeys/register/start",
        Some(&cookie),
        &json!({}),
    )
    .await;
    let algs: Vec<i64> = opts["pubKeyCredParams"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["alg"].as_i64().unwrap())
        .collect();
    assert_eq!(algs, [-49, -48, -50]);
    assert_eq!(opts["attestation"], "none");

    let mut a = Authenticator::new(ML_DSA_65, "localhost");
    let (status, body) = register(&s, &cookie, &a).await;
    assert_eq!(status, 200, "{body}");

    // ES256 is refused in strict mode.
    let (status, body) = register(&s, &cookie, &Authenticator::new(ES256, "localhost")).await;
    assert_eq!(status, 400);
    assert_eq!(body["error"], "only ML-DSA passkeys are accepted");

    let (status, _, page) = request(
        &s,
        &format!("GET /passkeys HTTP/1.1\r\nCookie: {cookie}"),
        "",
    )
    .await;
    assert_eq!(status, 200);
    assert!(
        page.contains("Test key") && page.contains("ML-DSA-65"),
        "{page}"
    );

    // Login sets a working session cookie.
    let c = login_start(&s).await;
    let finish = login_body(&mut a, &c);
    let (status, headers, body) = post_json(&s, "/api/passkeys/login/finish", None, &finish).await;
    assert_eq!(status, 200, "{body}");
    let new_cookie = cookie_of(&headers);
    assert!(new_cookie.starts_with("__Host-keiko_session="));
    let (status, _, _) = request(
        &s,
        &format!("GET /api/me HTTP/1.1\r\nCookie: {new_cookie}"),
        "",
    )
    .await;
    assert_eq!(status, 200);

    // The challenge is single-use.
    let (status, _, _) = post_json(&s, "/api/passkeys/login/finish", None, &finish).await;
    assert_eq!(status, 401);

    // Counter regression.
    let c = login_start(&s).await;
    a.sign_count = 0;
    let (status, _, _) = post_json(
        &s,
        "/api/passkeys/login/finish",
        None,
        &login_body(&mut a, &c),
    )
    .await;
    assert_eq!(status, 401);

    // Expired challenge.
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).unwrap();
    sqlx::query("INSERT INTO passkey_challenges VALUES (?, 'login', '2000-01-01T00:00:00.000Z')")
        .bind(B64.encode(bytes))
        .execute(&s.db)
        .await
        .unwrap();
    a.sign_count = 10;
    let (status, _, _) = post_json(
        &s,
        "/api/passkeys/login/finish",
        None,
        &login_body(&mut a, &bytes),
    )
    .await;
    assert_eq!(status, 401);

    // A register challenge doesn't work for login.
    let (_, _, opts) = post_json(
        &s,
        "/api/passkeys/register/start",
        Some(&cookie),
        &json!({}),
    )
    .await;
    let (status, _, _) = post_json(
        &s,
        "/api/passkeys/login/finish",
        None,
        &login_body(&mut a, &challenge(&opts)),
    )
    .await;
    assert_eq!(status, 401);

    // Delete.
    let id: String = sqlx::query_scalar("SELECT id FROM passkeys")
        .fetch_one(&s.db)
        .await
        .unwrap();
    let (status, headers, _) = request(
        &s,
        &format!("POST /passkeys/{id}/delete HTTP/1.1\r\nOrigin: {ORIGIN}\r\nCookie: {cookie}"),
        "",
    )
    .await;
    assert_eq!(status, 303);
    assert_eq!(header(&headers, "location"), Some("/passkeys"));
    let c = login_start(&s).await;
    let (status, _, _) = post_json(
        &s,
        "/api/passkeys/login/finish",
        None,
        &login_body(&mut a, &c),
    )
    .await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn cross_origin_request_is_refused() {
    let s = start(AcmeChallenge::Disabled).await;
    let (status, _, _) = request(
        &s,
        "POST /api/passkeys/login/start HTTP/1.1\r\nOrigin: https://evil.example\r\nContent-Type: application/json",
        "{}",
    )
    .await;
    assert_eq!(status, 403);
}

#[tokio::test]
async fn login_page_offers_passkey_first_and_script_is_served() {
    let s = start(AcmeChallenge::Disabled).await;
    let (status, _, page) = request(&s, "GET /login HTTP/1.1", "").await;
    assert_eq!(status, 200);
    let passkey = page.find("passkey-login").unwrap();
    let token = page.find("name=\"token\"").unwrap();
    assert!(passkey < token);
    assert!(page.contains("src=\"/passkeys.js\""));
    let (status, headers, js) = request(&s, "GET /passkeys.js HTTP/1.1", "").await;
    assert_eq!(status, 200);
    assert!(
        header(&headers, "content-type")
            .unwrap()
            .starts_with("text/javascript")
    );
    assert!(js.contains("navigator.credentials.get"));
    assert_eq!(
        header(&headers, "content-security-policy"),
        Some("default-src 'self'")
    );
}
