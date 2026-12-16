//! The one-question write page: `GET`/`POST /write/{session_id}` (DESIGN §2).

use axum::extract::{Form, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use keiko_core::{EntryKind, Question};
use maud::html;
use serde::Deserialize;

use crate::app::AppState;
use crate::auth::SessionAccess;
use crate::store;
use crate::web::layout::{Markup, page};

/// Longer fields get `413`.
pub const MAX_FIELD_BYTES: usize = 16 * 1024;
/// Two fields, each percent-encoded at up to 3 bytes per byte, plus slack.
pub const MAX_BODY_BYTES: usize = 6 * MAX_FIELD_BYTES + 1024;

/// The signed-link query, carried into the form's action so link-only access can save.
#[derive(Deserialize)]
pub struct Link {
    exp: Option<String>,
    sig: Option<String>,
}

impl Link {
    /// `?exp=…&sig=…` if both look valid, else empty. `SessionAccess` has already checked them.
    fn query(&self) -> String {
        match (self.exp.as_deref(), self.sig.as_deref()) {
            (Some(exp), Some(sig))
                if exp.parse::<i64>().is_ok() && sig.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                format!("?exp={exp}&sig={sig}")
            }
            _ => String::new(),
        }
    }
}

#[derive(Deserialize)]
pub struct WriteForm {
    #[serde(default)]
    reflection: String,
    #[serde(default)]
    intention: String,
}

fn internal_error(e: sqlx::Error) -> Response {
    tracing::error!(error = %e, "write page query failed");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}

/// The session's question: the one asked at Leave, or a new pick.
async fn prompt(state: &AppState, s: &store::Session) -> Result<&'static Question, sqlx::Error> {
    if let Some(q) = store::session_prompt(&state.db, &s.id).await? {
        return Ok(q);
    }
    let mut conn = state.db.acquire().await?;
    store::ask_question(&mut conn, &s.id, s.session_type).await
}

/// Session, dōjō name and question, or `404` if the session doesn't exist.
async fn load(
    state: &AppState,
    id: &str,
) -> Result<(store::Session, String, &'static Question), Response> {
    let Some(s) = store::session(&state.db, id)
        .await
        .map_err(internal_error)?
    else {
        return Err(StatusCode::NOT_FOUND.into_response());
    };
    let dojo = store::dojo_name(&state.db, &s.dojo_id)
        .await
        .map_err(internal_error)?
        .unwrap_or_else(|| s.dojo_id.clone());
    let q = prompt(state, &s).await.map_err(internal_error)?;
    Ok((s, dojo, q))
}

fn meta(s: &store::Session, dojo: &str) -> Markup {
    html! { p.meta { (s.local_date.strftime("%A %-d %B %Y")) " · " (dojo) } }
}

pub async fn write_page(
    access: SessionAccess,
    State(state): State<AppState>,
    Query(link): Query<Link>,
) -> Response {
    let (s, dojo, q) = match load(&state, &access.session_id).await {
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
    let action = format!("/write/{}{}", s.id, link.query());
    Html(
        page(
            "Write",
            html! {
                (meta(&s, &dojo))
                form method="post" action=(action) {
                    label for="reflection" { strong { (q.text) } }
                    textarea #reflection name="reflection" rows="6" { (reflection) }
                    label for="intention" { "One thing to work on next time" }
                    textarea #intention .small name="intention" rows="2" { (intention) }
                    button { "Save" }
                }
            },
        )
        .into_string(),
    )
    .into_response()
}

pub async fn save(
    access: SessionAccess,
    State(state): State<AppState>,
    Query(link): Query<Link>,
    Form(form): Form<WriteForm>,
) -> Response {
    if form.reflection.len() > MAX_FIELD_BYTES || form.intention.len() > MAX_FIELD_BYTES {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let (s, dojo, q) = match load(&state, &access.session_id).await {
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
    let back = format!("/write/{}{}", s.id, link.query());
    Html(
        page(
            "Saved",
            html! {
                (meta(&s, &dojo))
                p { strong { "Saved." } }
                @if !intention.is_empty() {
                    p { "Next time: " (intention) }
                }
                p { a href=(back) { "Edit" } }
            },
        )
        .into_string(),
    )
    .into_response()
}
