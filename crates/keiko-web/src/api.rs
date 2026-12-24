//! JSON calls to keiko-server. Same origin, so the session cookie goes along.

use gloo_net::http::Request;
use keiko_core::Catalog;
use keiko_core::sync::{SyncRequest, SyncResponse, Table};
use serde::{Deserialize, Serialize};

/// Requests are skipped while the browser reports offline: in airplane mode,
/// a request from an iOS home-screen app pops up a system alert.
fn online() -> bool {
    web_sys::window().is_none_or(|w| w.navigator().on_line())
}

const OFFLINE: &str = "offline";

/// `GET /api/requirements`.
pub async fn requirements() -> Result<Catalog, String> {
    if !online() {
        return Err(OFFLINE.into());
    }
    let resp = Request::get("/api/requirements")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    match resp.status() {
        200 => resp.json().await.map_err(|e| e.to_string()),
        401 => Err("signed out".into()),
        s => Err(format!("HTTP {s}")),
    }
}

/// Why `POST /api/sync` failed.
#[derive(Debug, Clone, PartialEq)]
pub enum SyncError {
    /// No response: offline or unreachable.
    Network(String),
    /// `401`: signed out.
    Unauthorized,
    /// `400 bad cursor`.
    BadCursor,
    /// `422`: the server rejected this change; nothing was applied.
    Invalid {
        table: Table,
        id: String,
        reason: String,
    },
    /// Any other failure.
    Http(String),
}

#[derive(Deserialize)]
struct ErrorBody {
    error: String,
    table: Option<String>,
    id: Option<String>,
    field: Option<String>,
    reason: Option<String>,
}

/// `POST /api/sync`.
pub async fn sync(req: &SyncRequest) -> Result<SyncResponse, SyncError> {
    if !online() {
        return Err(SyncError::Network(OFFLINE.into()));
    }
    let resp = Request::post("/api/sync")
        .json(req)
        .map_err(|e| SyncError::Http(e.to_string()))?
        .send()
        .await
        .map_err(|e| SyncError::Network(e.to_string()))?;
    let status = resp.status();
    if status == 200 {
        return resp
            .json()
            .await
            .map_err(|e| SyncError::Http(e.to_string()));
    }
    let body: Option<ErrorBody> = resp.json().await.ok();
    let error = body.as_ref().map_or("", |b| b.error.as_str());
    Err(match (status, error) {
        (401, _) => SyncError::Unauthorized,
        (400, "bad cursor") => SyncError::BadCursor,
        (422, _) => match body.and_then(|b| {
            let table = b.table?.parse().ok()?;
            let reason = match (b.field, b.reason) {
                (Some(f), Some(r)) => format!("{f}: {r}"),
                (None, Some(r)) => r,
                (_, None) => b.error,
            };
            Some(SyncError::Invalid {
                table,
                id: b.id?,
                reason,
            })
        }) {
            Some(e) => e,
            None => SyncError::Http("HTTP 422".into()),
        },
        _ if error.is_empty() => SyncError::Http(format!("HTTP {status}")),
        _ => SyncError::Http(format!("HTTP {status}: {error}")),
    })
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SyncError::Network(e) => write!(f, "network: {e}"),
            SyncError::Unauthorized => f.write_str("signed out"),
            SyncError::BadCursor => f.write_str("bad cursor"),
            SyncError::Invalid { table, id, reason } => write!(f, "{table} {id}: {reason}"),
            SyncError::Http(e) => f.write_str(e),
        }
    }
}

/// One `GET /api/prompts` item: the question asked for a session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Prompt {
    pub session_id: String,
    pub prompt_key: String,
}

#[derive(Deserialize)]
struct PromptsBody {
    prompts: Vec<Prompt>,
}

/// `GET /api/prompts`: newest first.
pub async fn prompts() -> Result<Vec<Prompt>, String> {
    if !online() {
        return Err(OFFLINE.into());
    }
    let resp = Request::get("/api/prompts")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    match resp.status() {
        200 => resp
            .json::<PromptsBody>()
            .await
            .map(|b| b.prompts)
            .map_err(|e| e.to_string()),
        s => Err(format!("HTTP {s}")),
    }
}

/// `GET /api/sessions/{id}/write`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct WritePage {
    pub local_date: String,
    pub dojo: String,
    pub prompt_key: String,
    pub question: String,
    pub reflection: String,
    pub intention: String,
}

/// Why a write API call failed.
#[derive(Debug, Clone, PartialEq)]
pub enum WriteError {
    /// No response: offline or unreachable.
    Network(String),
    /// `401`/`403`: no cookie, or the link is bad or expired.
    Denied,
    NotFound,
    Http(String),
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WriteError::Network(_) => f.write_str("offline"),
            WriteError::Denied => f.write_str("this link has expired; sign in to write"),
            WriteError::NotFound => f.write_str("session not found"),
            WriteError::Http(e) => f.write_str(e),
        }
    }
}

fn write_url(session_id: &str, link: &str) -> String {
    let id = js_sys::encode_uri_component(session_id);
    if link.is_empty() {
        format!("/api/sessions/{id}/write")
    } else {
        format!("/api/sessions/{id}/write?{link}")
    }
}

fn write_status(status: u16) -> WriteError {
    match status {
        401 | 403 => WriteError::Denied,
        404 => WriteError::NotFound,
        s => WriteError::Http(format!("HTTP {s}")),
    }
}

/// `GET /api/sessions/{id}/write`, with the cookie or `link` (`exp=…&sig=…`, or empty).
pub async fn write_page(session_id: &str, link: &str) -> Result<WritePage, WriteError> {
    if !online() {
        return Err(WriteError::Network(OFFLINE.into()));
    }
    let resp = Request::get(&write_url(session_id, link))
        .send()
        .await
        .map_err(|e| WriteError::Network(e.to_string()))?;
    match resp.status() {
        200 => resp
            .json()
            .await
            .map_err(|e| WriteError::Http(e.to_string())),
        s => Err(write_status(s)),
    }
}

/// `POST /api/sessions/{id}/write`.
pub async fn save_write(
    session_id: &str,
    link: &str,
    reflection: &str,
    intention: &str,
) -> Result<(), WriteError> {
    if !online() {
        return Err(WriteError::Network(OFFLINE.into()));
    }
    let body = serde_json::json!({ "reflection": reflection, "intention": intention });
    let resp = Request::post(&write_url(session_id, link))
        .json(&body)
        .map_err(|e| WriteError::Http(e.to_string()))?
        .send()
        .await
        .map_err(|e| WriteError::Network(e.to_string()))?;
    match resp.status() {
        200 => Ok(()),
        s => Err(write_status(s)),
    }
}

async fn push_response<T: serde::de::DeserializeOwned>(
    req: Result<gloo_net::http::Request, gloo_net::Error>,
) -> Result<T, String> {
    if !online() {
        return Err("You're offline.".into());
    }
    let resp = req
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| e.to_string())?;
    match resp.status() {
        200 => resp.json().await.map_err(|e| e.to_string()),
        401 => Err("Sign in first.".into()),
        s => Err(format!("HTTP {s}")),
    }
}

/// `GET /api/push/key`: the `applicationServerKey`.
pub async fn push_key() -> Result<String, String> {
    #[derive(Deserialize)]
    struct Body {
        key: String,
    }
    push_response::<Body>(Request::get("/api/push/key").build())
        .await
        .map(|b| b.key)
}

/// `POST /api/push/subscribe`.
pub async fn push_subscribe(endpoint: &str) -> Result<(), String> {
    let body = serde_json::json!({ "endpoint": endpoint });
    push_response::<serde_json::Value>(Request::post("/api/push/subscribe").json(&body))
        .await
        .map(drop)
}

/// `POST /api/push/unsubscribe`.
pub async fn push_unsubscribe(endpoint: &str) -> Result<(), String> {
    let body = serde_json::json!({ "endpoint": endpoint });
    push_response::<serde_json::Value>(Request::post("/api/push/unsubscribe").json(&body))
        .await
        .map(drop)
}

/// How many devices' push services accepted a test push.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct PushTest {
    pub sent: usize,
    pub total: usize,
}

/// `POST /api/push/test`.
pub async fn push_test() -> Result<PushTest, String> {
    push_response(Request::post("/api/push/test").build()).await
}
