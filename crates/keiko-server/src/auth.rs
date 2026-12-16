//! Web auth for M1: login token, cookie sessions, signed links, CSRF origin check.
//! Passkeys (`web::passkeys`) are offered first; the login token stays for bootstrap and recovery.

use axum::extract::{Form, FromRequestParts, Query, RawPathParams, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Redirect, Response};
use hmac::{Hmac, KeyInit, Mac};
use jiff::{SignedDuration, Timestamp};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::app::AppState;
use crate::rfc3339;

/// `__Host-` makes browsers require `Secure`, `Path=/` and no `Domain`.
pub const COOKIE_NAME: &str = "__Host-keiko_session";
pub const SESSION_LIFETIME: SignedDuration = SignedDuration::from_hours(30 * 24);
pub const LINK_LIFETIME: SignedDuration = SignedDuration::from_hours(7 * 24);
/// Domain separation for the signed-link HMAC input.
const LINK_TAG: &[u8] = b"keiko-nisshi link v1\0";

/// HMAC-SHA-256 key for signed links. Never logged.
#[derive(Clone)]
pub struct LinkKey([u8; 32]);

impl LinkKey {
    pub fn new(key: [u8; 32]) -> Self {
        Self(key)
    }

    fn mac(&self, session_id: &str, expires_at: i64) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.0).expect("any key length");
        mac.update(LINK_TAG);
        mac.update(&(session_id.len() as u64).to_be_bytes());
        mac.update(session_id.as_bytes());
        mac.update(&expires_at.to_be_bytes());
        mac
    }
}

/// Hex HMAC-SHA-256 over `tag || u64be(len(session_id)) || session_id || i64be(expires_at)`.
/// `expires_at` is Unix seconds.
pub fn sign_link(key: &LinkKey, session_id: &str, expires_at: i64) -> String {
    hex::encode(key.mac(session_id, expires_at).finalize().into_bytes())
}

/// True if `sig` is valid for exactly this session and `expires_at` is in the future.
/// The signature is compared in constant time.
pub fn verify_link(key: &LinkKey, session_id: &str, expires_at: i64, sig: &str) -> bool {
    if expires_at <= Timestamp::now().as_second() {
        return false;
    }
    let Ok(sig) = hex::decode(sig) else {
        return false;
    };
    key.mac(session_id, expires_at).verify_slice(&sig).is_ok()
}

/// Query string (`exp=…&sig=…`) granting access to one session for `LINK_LIFETIME`.
pub fn link_query(key: &LinkKey, session_id: &str) -> String {
    let exp = (Timestamp::now() + LINK_LIFETIME).as_second();
    format!("exp={exp}&sig={}", sign_link(key, session_id, exp))
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

fn session_cookie(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|c| c.trim().split_once('='))
        .find(|(name, _)| *name == COOKIE_NAME)
        .map(|(_, value)| value)
}

fn internal_error(e: sqlx::Error) -> Response {
    tracing::error!(error = %e, "web_sessions query failed");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}

/// Whether the request carries a cookie for a live session.
pub(crate) async fn has_valid_session(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<bool, Response> {
    let Some(value) = session_cookie(headers) else {
        return Ok(false);
    };
    let found: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM web_sessions WHERE id_sha256 = ? AND expires_at > ?")
            .bind(hex::encode(sha256(value.as_bytes())))
            .bind(rfc3339(Timestamp::now()))
            .fetch_optional(&state.db)
            .await
            .map_err(internal_error)?;
    Ok(found.is_some())
}

/// The signed-in user. Without a valid session cookie, redirects to `/login` (`303`).
pub struct User;

impl FromRequestParts<AppState> for User {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        if has_valid_session(state, &parts.headers).await? {
            Ok(User)
        } else {
            Err(Redirect::to("/login").into_response())
        }
    }
}

/// The signed-in user, for JSON APIs. Without a valid session cookie: `401`
/// `{"ok": false, "error": "unauthorized"}`.
pub struct ApiUser;

impl FromRequestParts<AppState> for ApiUser {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        if has_valid_session(state, &parts.headers).await? {
            Ok(ApiUser)
        } else {
            Err((
                StatusCode::UNAUTHORIZED,
                axum::Json(serde_json::json!({ "ok": false, "error": "unauthorized" })),
            )
                .into_response())
        }
    }
}

/// Access to one training session: a valid cookie, or a valid signed link
/// (`?exp=…&sig=…`) for exactly the `{session_id}` path parameter. A link sets no cookie.
/// Rejections: `403` for a bad or expired link, otherwise `303` to `/login`.
pub struct SessionAccess {
    pub session_id: String,
}

#[derive(Deserialize)]
struct LinkParams {
    exp: Option<i64>,
    sig: Option<String>,
}

impl FromRequestParts<AppState> for SessionAccess {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        let params = RawPathParams::from_request_parts(parts, state)
            .await
            .map_err(IntoResponse::into_response)?;
        let Some(session_id) = params
            .iter()
            .find(|(k, _)| *k == "session_id")
            .map(|(_, v)| v.to_owned())
        else {
            tracing::error!("SessionAccess used on a route without {{session_id}}");
            return Err(StatusCode::INTERNAL_SERVER_ERROR.into_response());
        };
        if has_valid_session(state, &parts.headers).await? {
            return Ok(SessionAccess { session_id });
        }
        let link = Query::<LinkParams>::from_request_parts(parts, state)
            .await
            .map_err(|_| StatusCode::FORBIDDEN.into_response())?;
        match (link.exp, link.sig.as_deref()) {
            (Some(exp), Some(sig)) if verify_link(&state.link_key, &session_id, exp, sig) => {
                Ok(SessionAccess { session_id })
            }
            (None, None) => Err(Redirect::to("/login").into_response()),
            _ => Err(StatusCode::FORBIDDEN.into_response()),
        }
    }
}

/// Rejects state-changing requests whose `Origin` is present and isn't ours (`403`).
pub async fn csrf(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let safe = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    if !safe
        && req
            .headers()
            .get(header::ORIGIN)
            .is_some_and(|o| o.as_bytes() != state.origin.as_bytes())
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(req).await
}

/// Adds `Content-Security-Policy` and `X-Content-Type-Options` to every response.
/// Only `/app/*` (the wasm app) also gets `'wasm-unsafe-eval'` for scripts.
pub async fn security_headers(req: Request, next: Next) -> Response {
    let path = req.uri().path();
    let csp = if path == "/app" || path.starts_with("/app/") {
        "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'"
    } else {
        "default-src 'self'"
    };
    let mut resp = next.run(req).await;
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(csp),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    resp
}

/// Passkey first; the login token stays for bootstrap and recovery.
const LOGIN_PAGE: &str = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width\"><title>Sign in</title>\
<link rel=\"stylesheet\" href=\"/style.css\"><script src=\"/passkeys.js\" defer></script></head><body>\
<button type=\"button\" id=\"passkey-login\">Sign in with a passkey</button>\
<p id=\"passkey-status\" class=\"meta\"></p>\
<form method=\"post\" action=\"/login\"><label>Or the login token \
<input type=\"password\" name=\"token\" autocomplete=\"current-password\" required></label> \
<button>Sign in</button></form></body></html>";

pub async fn login_page() -> Html<&'static str> {
    Html(LOGIN_PAGE)
}

#[derive(Deserialize)]
pub struct LoginForm {
    token: String,
}

pub async fn login(State(state): State<AppState>, Form(form): Form<LoginForm>) -> Response {
    if !state.login_limiter.allow() {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    }
    let actual = sha256(form.token.trim().as_bytes());
    if !bool::from(actual.ct_eq(&state.login_token_sha256)) {
        return (StatusCode::UNAUTHORIZED, Html(LOGIN_PAGE)).into_response();
    }
    match new_session(&state).await {
        Ok(cookie) => {
            tracing::info!(method = "token", "web login");
            ([(header::SET_COOKIE, cookie)], Redirect::to("/app/")).into_response()
        }
        Err(resp) => resp,
    }
}

/// Create a web session. Returns the `Set-Cookie` value.
pub(crate) async fn new_session(state: &AppState) -> Result<String, Response> {
    let mut secret = [0u8; 32];
    if getrandom::fill(&mut secret).is_err() {
        tracing::error!("getrandom failed");
        return Err(StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }
    let value = hex::encode(secret);
    let now = Timestamp::now();
    let mut tx = state.db.begin().await.map_err(internal_error)?;
    let result = async {
        sqlx::query("DELETE FROM web_sessions WHERE expires_at <= ?")
            .bind(rfc3339(now))
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO web_sessions (id_sha256, created_at, expires_at) VALUES (?, ?, ?)",
        )
        .bind(hex::encode(sha256(value.as_bytes())))
        .bind(rfc3339(now))
        .bind(rfc3339(now + SESSION_LIFETIME))
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    }
    .await;
    result.map_err(internal_error)?;
    Ok(format!(
        "{COOKIE_NAME}={value}; Max-Age={}; Path=/; Secure; HttpOnly; SameSite=Strict",
        SESSION_LIFETIME.as_secs()
    ))
}

pub async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(value) = session_cookie(&headers) {
        let result = sqlx::query("DELETE FROM web_sessions WHERE id_sha256 = ?")
            .bind(hex::encode(sha256(value.as_bytes())))
            .execute(&state.db)
            .await;
        if let Err(e) = result {
            return internal_error(e);
        }
    }
    let cookie = format!("{COOKIE_NAME}=; Max-Age=0; Path=/; Secure; HttpOnly; SameSite=Strict");
    ([(header::SET_COOKIE, cookie)], Redirect::to("/login")).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn random_key() -> [u8; 32] {
        let mut k = [0u8; 32];
        getrandom::fill(&mut k).unwrap();
        k
    }

    #[test]
    fn link_signature_binds_session_and_expiry() {
        let (k, other) = (random_key(), random_key());
        assert_ne!(k, other);
        let key = || LinkKey::new(k);
        let exp = (Timestamp::now() + SignedDuration::from_hours(1)).as_second();
        let sig = sign_link(&key(), "abc", exp);
        assert!(verify_link(&key(), "abc", exp, &sig));
        assert!(!verify_link(&key(), "abd", exp, &sig));
        assert!(!verify_link(&key(), "abc", exp + 1, &sig));
        assert!(!verify_link(&LinkKey::new(other), "abc", exp, &sig));
        assert!(!verify_link(&key(), "abc", exp, "zz"));
        assert!(!verify_link(&key(), "abc", exp, &sig[..62]));
    }

    #[test]
    fn expired_link_fails() {
        let key = LinkKey::new(random_key());
        let exp = Timestamp::now().as_second() - 1;
        assert!(!verify_link(&key, "abc", exp, &sign_link(&key, "abc", exp)));
    }

    #[test]
    fn cookie_parsing_finds_only_our_name() {
        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            "a=1; __Host-keiko_session=xyz; b=2".parse().unwrap(),
        );
        assert_eq!(session_cookie(&h), Some("xyz"));
        h.insert(header::COOKIE, "x__Host-keiko_session=xyz".parse().unwrap());
        assert_eq!(session_cookie(&h), None);
    }
}
