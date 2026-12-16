//! JSON calls to keiko-server. Same origin, so the session cookie goes along.

use gloo_net::http::Request;
use keiko_core::Catalog;
use keiko_core::sync::{SyncRequest, SyncResponse, Table};
use serde::Deserialize;

/// `GET /api/me`: `Ok(true)` if signed in, `Ok(false)` on `401`.
pub async fn signed_in() -> Result<bool, String> {
    let resp = Request::get("/api/me")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    match resp.status() {
        200 => Ok(true),
        401 => Ok(false),
        s => Err(format!("HTTP {s}")),
    }
}

/// `GET /api/requirements`.
pub async fn requirements() -> Result<Catalog, String> {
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
