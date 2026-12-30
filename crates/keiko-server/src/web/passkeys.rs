//! Passkeys (DESIGN §8): `GET /passkeys`, `POST /passkeys/{id}/delete`, `GET /passkeys.js`,
//! and the JSON ceremonies under `/api/passkeys/{register,login}/{start,finish}`.
//! Verification is in `crate::webauthn`.

use axum::extract::DefaultBodyLimit;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::{Json, Router, routing::get, routing::post};
use jiff::{SignedDuration, Timestamp};
use maud::html;
use serde::Deserialize;
use serde_json::json;

use crate::app::AppState;
use crate::auth::{User, new_session};
use crate::rfc3339;
use crate::web::layout::page;
use crate::webauthn::{self, Alg, Assertion, Rp, Stored, b64, unb64};

/// Challenges expire after this.
pub const CHALLENGE_LIFETIME: SignedDuration = SignedDuration::from_mins(5);
/// Room for an ML-DSA-87 key or signature, base64url-encoded.
pub const MAX_BODY_BYTES: usize = 32 * 1024;
const MAX_NAME_CHARS: usize = 64;
/// One user: a fixed user handle.
const USER_ID: &[u8] = b"keiko-nisshi owner";
const TIMEOUT_MS: u32 = 120_000;
const SCRIPT: &str = include_str!("passkeys.js");

/// The passkey routes, merged into `app::router`.
pub fn routes() -> Router<AppState> {
    let limit = || DefaultBodyLimit::max(MAX_BODY_BYTES);
    Router::new()
        .route("/passkeys", get(passkeys_page))
        .route("/passkeys.js", get(script))
        .route("/passkeys/{id}/delete", post(delete))
        .route("/api/passkeys/register/start", post(register_start))
        .route(
            "/api/passkeys/register/finish",
            post(register_finish).layer(limit()),
        )
        .route("/api/passkeys/login/start", post(login_start))
        .route(
            "/api/passkeys/login/finish",
            post(login_finish).layer(limit()),
        )
}

fn rp(state: &AppState) -> Rp {
    Rp::new(&state.origin, state.passkey_strict)
}

fn fail(status: StatusCode, msg: &str) -> Response {
    (status, Json(json!({ "ok": false, "error": msg }))).into_response()
}

fn db_error(e: sqlx::Error) -> Response {
    tracing::error!(error = %e, "passkeys query failed");
    fail(StatusCode::INTERNAL_SERVER_ERROR, "storage error")
}

/// Store a new single-use challenge for `purpose` and return it.
async fn new_challenge(state: &AppState, purpose: &str) -> Result<String, Response> {
    let mut bytes = [0u8; 32];
    if getrandom::fill(&mut bytes).is_err() {
        tracing::error!("getrandom failed");
        return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, "rng"));
    }
    let challenge = b64(&bytes);
    let now = Timestamp::now();
    sqlx::query("DELETE FROM passkey_challenges WHERE expires_at <= ?")
        .bind(rfc3339(now))
        .execute(&state.db)
        .await
        .map_err(db_error)?;
    sqlx::query("INSERT INTO passkey_challenges (challenge, purpose, expires_at) VALUES (?, ?, ?)")
        .bind(&challenge)
        .bind(purpose)
        .bind(rfc3339(now + CHALLENGE_LIFETIME))
        .execute(&state.db)
        .await
        .map_err(db_error)?;
    Ok(challenge)
}

/// Consume the challenge named in `client_data_json`. `None` if unknown, used, or expired.
async fn take_challenge(
    state: &AppState,
    purpose: &str,
    client_data_json: &[u8],
) -> Result<Option<Vec<u8>>, Response> {
    let Ok(challenge) = webauthn::client_challenge(client_data_json) else {
        return Ok(None);
    };
    let expires: Option<String> = sqlx::query_scalar(
        "DELETE FROM passkey_challenges WHERE challenge = ? AND purpose = ? RETURNING expires_at",
    )
    .bind(&challenge)
    .bind(purpose)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    Ok(expires
        .filter(|e| *e > rfc3339(Timestamp::now()))
        .and_then(|_| unb64(&challenge).ok()))
}

/// `POST /api/passkeys/register/start`: creation options for `navigator.credentials.create()`.
async fn register_start(_: User, State(state): State<AppState>) -> Response {
    let challenge = match new_challenge(&state, "register").await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let existing: Vec<Vec<u8>> = match sqlx::query_scalar("SELECT credential_id FROM passkeys")
        .fetch_all(&state.db)
        .await
    {
        Ok(ids) => ids,
        Err(e) => return db_error(e),
    };
    let rp = rp(&state);
    let params: Vec<_> = rp
        .algs()
        .iter()
        .map(|a| json!({ "type": "public-key", "alg": a.cose() }))
        .collect();
    let exclude: Vec<_> = existing
        .iter()
        .map(|id| json!({ "type": "public-key", "id": b64(id) }))
        .collect();
    Json(json!({
        "challenge": challenge,
        "rp": { "id": rp.id, "name": "keiko-nisshi" },
        "user": { "id": b64(USER_ID), "name": "keiko-nisshi", "displayName": "keiko-nisshi" },
        "pubKeyCredParams": params,
        "excludeCredentials": exclude,
        "timeout": TIMEOUT_MS,
        "attestation": "none",
        "authenticatorSelection": { "residentKey": "required", "userVerification": "required" },
    }))
    .into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RegisterFinish {
    #[serde(default)]
    name: String,
    #[serde(rename = "clientDataJSON")]
    client_data_json: String,
    #[serde(rename = "attestationObject")]
    attestation_object: String,
}

/// `POST /api/passkeys/register/finish`: verify and store the credential.
async fn register_finish(
    _: User,
    State(state): State<AppState>,
    Json(body): Json<RegisterFinish>,
) -> Response {
    let (Ok(cd), Ok(att)) = (
        unb64(&body.client_data_json),
        unb64(&body.attestation_object),
    ) else {
        return fail(StatusCode::BAD_REQUEST, "bad encoding");
    };
    let name = body.name.trim();
    if name.chars().count() > MAX_NAME_CHARS {
        return fail(StatusCode::BAD_REQUEST, "name too long");
    }
    let name = if name.is_empty() { "Passkey" } else { name };
    let challenge = match take_challenge(&state, "register", &cd).await {
        Ok(Some(c)) => c,
        Ok(None) => return fail(StatusCode::BAD_REQUEST, "unknown or expired challenge"),
        Err(r) => return r,
    };
    let cred = match webauthn::verify_registration(&rp(&state), &challenge, &cd, &att) {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(error = %e, "passkey registration rejected");
            let msg = if matches!(e, webauthn::Error::Alg(_)) {
                "only ML-DSA passkeys are accepted"
            } else {
                "verification failed"
            };
            return fail(StatusCode::BAD_REQUEST, msg);
        }
    };
    let id = uuid::Uuid::now_v7().to_string();
    let result = sqlx::query(
        "INSERT INTO passkeys (id, credential_id, public_key, alg, sign_count, name, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(&cred.id)
    .bind(&cred.public_key)
    .bind(cred.alg.cose())
    .bind(cred.sign_count)
    .bind(name)
    .bind(crate::now_rfc3339())
    .execute(&state.db)
    .await;
    match result {
        Ok(_) => {
            tracing::info!(id, alg = cred.alg.name(), "passkey registered");
            Json(json!({ "ok": true, "id": id })).into_response()
        }
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
            fail(StatusCode::CONFLICT, "already registered")
        }
        Err(e) => db_error(e),
    }
}

/// `POST /api/passkeys/login/start`: request options for `navigator.credentials.get()`.
async fn login_start(State(state): State<AppState>) -> Response {
    if !state.login_limiter.allow() {
        return fail(StatusCode::TOO_MANY_REQUESTS, "rate limited");
    }
    let challenge = match new_challenge(&state, "login").await {
        Ok(c) => c,
        Err(r) => return r,
    };
    // Discoverable credentials: no allowCredentials, so IDs aren't shown before login.
    Json(json!({
        "challenge": challenge,
        "rpId": rp(&state).id,
        "timeout": TIMEOUT_MS,
        "userVerification": "required",
    }))
    .into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LoginFinish {
    id: String,
    #[serde(rename = "clientDataJSON")]
    client_data_json: String,
    #[serde(rename = "authenticatorData")]
    authenticator_data: String,
    signature: String,
}

/// `POST /api/passkeys/login/finish`: verify the assertion and set the session cookie.
async fn login_finish(State(state): State<AppState>, Json(body): Json<LoginFinish>) -> Response {
    if !state.login_limiter.allow() {
        return fail(StatusCode::TOO_MANY_REQUESTS, "rate limited");
    }
    let (Ok(cred_id), Ok(cd), Ok(ad), Ok(sig)) = (
        unb64(&body.id),
        unb64(&body.client_data_json),
        unb64(&body.authenticator_data),
        unb64(&body.signature),
    ) else {
        return fail(StatusCode::BAD_REQUEST, "bad encoding");
    };
    let denied = || fail(StatusCode::UNAUTHORIZED, "passkey not accepted");
    let challenge = match take_challenge(&state, "login", &cd).await {
        Ok(Some(c)) => c,
        Ok(None) => return denied(),
        Err(r) => return r,
    };
    let row: Option<(String, Vec<u8>, i64, i64)> = match sqlx::query_as(
        "SELECT id, public_key, alg, sign_count FROM passkeys WHERE credential_id = ?",
    )
    .bind(&cred_id)
    .fetch_optional(&state.db)
    .await
    {
        Ok(r) => r,
        Err(e) => return db_error(e),
    };
    let Some((id, public_key, alg, count)) = row else {
        return denied();
    };
    let (Some(alg), Ok(count)) = (Alg::from_cose(alg), u32::try_from(count)) else {
        return denied();
    };
    let stored = Stored {
        alg,
        public_key: &public_key,
        sign_count: count,
    };
    let assertion = Assertion {
        client_data_json: &cd,
        authenticator_data: &ad,
        signature: &sig,
    };
    let new_count = match webauthn::verify_assertion(&rp(&state), &challenge, &stored, &assertion) {
        Ok(n) => n,
        Err(e) => {
            tracing::warn!(error = %e, passkey = id, "passkey login rejected");
            return denied();
        }
    };
    // Compare-and-set, so two concurrent assertions can't both pass the counter check.
    let updated = sqlx::query(
        "UPDATE passkeys SET sign_count = ?, last_used_at = ? WHERE id = ? AND sign_count = ?",
    )
    .bind(new_count)
    .bind(crate::now_rfc3339())
    .bind(&id)
    .bind(count)
    .execute(&state.db)
    .await;
    match updated {
        Ok(r) if r.rows_affected() == 1 => {}
        Ok(_) => return denied(),
        Err(e) => return db_error(e),
    }
    match new_session(&state).await {
        Ok(cookie) => {
            tracing::info!(
                method = "passkey",
                passkey = id,
                alg = alg.name(),
                "web login"
            );
            ([(header::SET_COOKIE, cookie)], Json(json!({ "ok": true }))).into_response()
        }
        Err(r) => r,
    }
}

/// `GET /passkeys`: list credentials and register a new one.
async fn passkeys_page(_: User, State(state): State<AppState>) -> Response {
    let rows: Vec<(String, String, i64, String, Option<String>)> = match sqlx::query_as(
        "SELECT id, name, alg, created_at, last_used_at FROM passkeys ORDER BY created_at",
    )
    .fetch_all(&state.db)
    .await
    {
        Ok(r) => r,
        Err(e) => return db_error(e),
    };
    let day = |t: &str| t.get(..10).unwrap_or(t).to_owned();
    let body = html! {
        @if state.passkey_strict {
            p.meta { "Only ML-DSA (post-quantum) passkeys are accepted." }
        } @else {
            p.meta { "PASSKEY_STRICT=false: ES256 passkeys are accepted too." }
        }
        @if rows.is_empty() {
            p { "No passkeys yet." }
        }
        ul.rows {
            @for (id, name, alg, created, used) in &rows {
                li {
                    (name) " "
                    span.meta {
                        (Alg::from_cose(*alg).map_or("unknown", Alg::name))
                        ", added " (day(created))
                        @if let Some(u) = used { ", last used " (day(u)) }
                    }
                    form method="post" action={ "/passkeys/" (id) "/delete" } {
                        button.link { "Delete" }
                    }
                }
            }
        }
        div.form {
            label { "Name " input #passkey-name type="text" maxlength=(MAX_NAME_CHARS) placeholder="Passkey"; }
            button #passkey-register type="button" { "Register a passkey" }
        }
        p #passkey-status .meta {}
        p { a href="/app/" { "Home" } }
        script src="/passkeys.js" defer {}
    };
    Html(page("Passkeys", body).into_string()).into_response()
}

/// `POST /passkeys/{id}/delete`.
async fn delete(_: User, State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match sqlx::query("DELETE FROM passkeys WHERE id = ?")
        .bind(&id)
        .execute(&state.db)
        .await
    {
        Ok(r) if r.rows_affected() == 1 => {
            tracing::info!(id, "passkey deleted");
            Redirect::to("/passkeys").into_response()
        }
        Ok(_) => StatusCode::NOT_FOUND.into_response(),
        Err(e) => db_error(e),
    }
}

/// `GET /passkeys.js`.
async fn script() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        SCRIPT,
    )
}
