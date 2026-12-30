//! The write API behind the PWA's `/app/write/{session_id}` (DESIGN §2).
//!
//! `GET`/`POST /api/sessions/{session_id}/write` (cookie or signed link): the
//! session and its entries; save the reflection, intention and instructor. A link
//! authenticates each request for its one session and sets no cookie.

use axum::Json;
use axum::extract::{FromRequestParts, State};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use keiko_core::EntryKind;
use serde::Deserialize;

use crate::app::AppState;
use crate::auth::SessionAccess;
use crate::store;

/// Longer fields get `413`.
pub const MAX_FIELD_BYTES: usize = 16 * 1024;
/// Three fields, each JSON-escaped at up to 6 bytes per byte, plus slack.
pub const MAX_BODY_BYTES: usize = 18 * MAX_FIELD_BYTES + 1024;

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

/// Session and dōjō name, or `404`.
async fn load(state: &AppState, id: &str) -> Result<(store::Session, String), Response> {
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
    Ok((s, dojo))
}

/// `GET /api/sessions/{session_id}/write`: `{"ok": true, "session_id", "local_date",
/// "dojo", "session_type", "instructor", "reflection", "intention"}`
/// (`instructor` and entries are `""` when absent).
pub async fn get_write(access: ApiSessionAccess, State(state): State<AppState>) -> Response {
    let (s, dojo) = match load(&state, &access.0.session_id).await {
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
        "instructor": s.instructor.unwrap_or_default(),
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
    #[serde(default)]
    instructor: String,
}

/// `POST /api/sessions/{session_id}/write` with `{"reflection", "intention",
/// "instructor"}`: one `reflection` and one `intention` entry per session, and the
/// session's instructor. Saving again updates them; an empty entry soft-deletes, an
/// empty instructor clears. `{"ok": true}`.
pub async fn post_write(
    access: ApiSessionAccess,
    State(state): State<AppState>,
    body: axum::body::Bytes,
) -> Response {
    let Ok(form) = serde_json::from_slice::<WriteBody>(&body) else {
        return error(StatusCode::BAD_REQUEST, "bad request");
    };
    if form.reflection.len() > MAX_FIELD_BYTES
        || form.intention.len() > MAX_FIELD_BYTES
        || form.instructor.len() > MAX_FIELD_BYTES
    {
        return error(StatusCode::PAYLOAD_TOO_LARGE, "payload too large");
    }
    let (s, _) = match load(&state, &access.0.session_id).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let (reflection, intention) = (form.reflection.trim(), form.intention.trim());
    let instructor = form.instructor.trim();
    let result = async {
        let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
        store::set_session_entry(&mut tx, &s.id, EntryKind::Reflection, reflection).await?;
        store::set_session_entry(&mut tx, &s.id, EntryKind::Intention, intention).await?;
        if instructor != s.instructor.as_deref().unwrap_or_default() {
            let value = (!instructor.is_empty()).then_some(instructor);
            store::set_instructor(&mut *tx, &s.id, value).await?;
        }
        tx.commit().await
    }
    .await;
    if let Err(e) = result {
        return internal_error(e);
    }
    tracing::info!(session_id = s.id, "write saved");
    Json(serde_json::json!({ "ok": true })).into_response()
}
