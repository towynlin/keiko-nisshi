//! The one-question write API behind the PWA's `/app/write/{session_id}` (DESIGN §2).
//!
//! - `GET /api/prompts` (cookie): the questions asked for recent sessions, so the
//!   PWA can show them offline.
//! - `GET`/`POST /api/sessions/{session_id}/write` (cookie or signed link): the
//!   session, its question and entries; save the reflection and intention. A link
//!   authenticates each request for its one session and sets no cookie.

use axum::Json;
use axum::extract::{FromRequestParts, State};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use keiko_core::{EntryKind, Question};
use serde::{Deserialize, Serialize};

use crate::app::AppState;
use crate::auth::{ApiUser, SessionAccess};
use crate::store;

/// Longer fields get `413`.
pub const MAX_FIELD_BYTES: usize = 16 * 1024;
/// Two fields, each JSON-escaped at up to 6 bytes per byte, plus slack.
pub const MAX_BODY_BYTES: usize = 12 * MAX_FIELD_BYTES + 1024;
/// How many prompts `GET /api/prompts` returns, newest first.
pub const PROMPTS_LIMIT: i64 = 200;

fn error(status: StatusCode, msg: &str) -> Response {
    (
        status,
        Json(serde_json::json!({ "ok": false, "error": msg })),
    )
        .into_response()
}

fn internal_error(e: sqlx::Error) -> Response {
    tracing::error!(error = %e, "write api query failed");
    error(StatusCode::INTERNAL_SERVER_ERROR, "storage error")
}

/// [`SessionAccess`] with JSON rejections: `401` without a cookie or link, `403` for a
/// bad or expired link.
pub struct ApiSessionAccess(SessionAccess);

impl FromRequestParts<AppState> for ApiSessionAccess {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        match SessionAccess::from_request_parts(parts, state).await {
            Ok(a) => Ok(Self(a)),
            Err(r) if r.status() == StatusCode::SEE_OTHER => {
                Err(error(StatusCode::UNAUTHORIZED, "unauthorized"))
            }
            Err(r) if r.status() == StatusCode::FORBIDDEN => {
                Err(error(StatusCode::FORBIDDEN, "bad link"))
            }
            Err(r) => Err(r),
        }
    }
}

#[derive(Serialize)]
struct PromptJson {
    session_id: String,
    prompt_key: String,
}

/// `GET /api/prompts`: `{"ok": true, "prompts": [{"session_id", "prompt_key"}]}`,
/// newest first, at most `PROMPTS_LIMIT`.
pub async fn prompts(_: ApiUser, State(state): State<AppState>) -> Response {
    let rows: Result<Vec<(String, String)>, _> = sqlx::query_as(
        "SELECT session_id, prompt_key FROM session_prompts \
         ORDER BY asked_at DESC, rowid DESC LIMIT ?",
    )
    .bind(PROMPTS_LIMIT)
    .fetch_all(&state.db)
    .await;
    match rows {
        Ok(rows) => {
            let prompts: Vec<PromptJson> = rows
                .into_iter()
                .map(|(session_id, prompt_key)| PromptJson {
                    session_id,
                    prompt_key,
                })
                .collect();
            Json(serde_json::json!({ "ok": true, "prompts": prompts })).into_response()
        }
        Err(e) => internal_error(e),
    }
}

/// Session, dōjō name and question (asked now if it wasn't at Leave), or `404`.
async fn load(
    state: &AppState,
    id: &str,
) -> Result<(store::Session, String, &'static Question), Response> {
    let Some(s) = store::session(&state.db, id)
        .await
        .map_err(internal_error)?
    else {
        return Err(error(StatusCode::NOT_FOUND, "not found"));
    };
    let dojo = store::dojo_name(&state.db, &s.dojo_id)
        .await
        .map_err(internal_error)?
        .unwrap_or_else(|| s.dojo_id.clone());
    let mut conn = state.db.acquire().await.map_err(internal_error)?;
    let q = store::ask_question(&mut conn, &s.id, s.session_type)
        .await
        .map_err(internal_error)?;
    Ok((s, dojo, q))
}

/// `GET /api/sessions/{session_id}/write`: `{"ok": true, "session_id", "local_date",
/// "dojo", "session_type", "prompt_key", "question", "reflection", "intention"}`
/// (entries are `""` when absent).
pub async fn get_write(access: ApiSessionAccess, State(state): State<AppState>) -> Response {
    let (s, dojo, q) = match load(&state, &access.0.session_id).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let entry = |kind| store::session_entry(&state.db, &s.id, kind);
    let (reflection, intention) = match (
        entry(EntryKind::Reflection).await,
        entry(EntryKind::Intention).await,
    ) {
        (Ok(r), Ok(i)) => (r.unwrap_or_default(), i.unwrap_or_default()),
        (Err(e), _) | (_, Err(e)) => return internal_error(e),
    };
    Json(serde_json::json!({
        "ok": true,
        "session_id": s.id,
        "local_date": s.local_date.to_string(),
        "dojo": dojo,
        "session_type": s.session_type.as_str(),
        "prompt_key": q.key,
        "question": q.text,
        "reflection": reflection,
        "intention": intention,
    }))
    .into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WriteBody {
    #[serde(default)]
    reflection: String,
    #[serde(default)]
    intention: String,
}

/// `POST /api/sessions/{session_id}/write` with `{"reflection", "intention"}`: one
/// `reflection` (with the session's `prompt_key`) and one `intention` entry per
/// session. Saving again updates them; an empty field soft-deletes. `{"ok": true}`.
pub async fn post_write(
    access: ApiSessionAccess,
    State(state): State<AppState>,
    body: axum::body::Bytes,
) -> Response {
    let Ok(form) = serde_json::from_slice::<WriteBody>(&body) else {
        return error(StatusCode::BAD_REQUEST, "bad request");
    };
    if form.reflection.len() > MAX_FIELD_BYTES || form.intention.len() > MAX_FIELD_BYTES {
        return error(StatusCode::PAYLOAD_TOO_LARGE, "payload too large");
    }
    let (s, _, q) = match load(&state, &access.0.session_id).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let (reflection, intention) = (form.reflection.trim(), form.intention.trim());
    let result = async {
        let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
        store::set_session_entry(
            &mut tx,
            &s.id,
            EntryKind::Reflection,
            Some(q.key),
            reflection,
        )
        .await?;
        store::set_session_entry(&mut tx, &s.id, EntryKind::Intention, None, intention).await?;
        tx.commit().await
    }
    .await;
    if let Err(e) = result {
        return internal_error(e);
    }
    tracing::info!(session_id = s.id, "write saved");
    Json(serde_json::json!({ "ok": true })).into_response()
}
