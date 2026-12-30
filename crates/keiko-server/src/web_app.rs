//! The keiko-web PWA under `/app/`, embedded at build time (see `build.rs`), and `GET /api/me`.

use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;

use crate::app::AppState;
use crate::auth;

mod assets {
    include!(concat!(env!("OUT_DIR"), "/web_assets.rs"));
}

pub use assets::{ASSETS, BUILT};

/// `/app`, `/app/` and `/app/{*path}`. Unknown paths without a file extension get
/// `index.html` (client-side routes); unknown files get `404`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/app", get(|| async { Redirect::permanent("/app/") }))
        .route("/app/", get(|| async { serve("") }))
        .route(
            "/app/{*path}",
            get(|Path(path): Path<String>| async move { serve(&path) }),
        )
}

fn asset(path: &str) -> Option<&'static [u8]> {
    ASSETS.iter().find(|(p, _)| *p == path).map(|(_, b)| *b)
}

fn serve(path: &str) -> Response {
    let (name, body) = match asset(path) {
        Some(body) if !path.is_empty() => (path, body),
        _ if path.rsplit('/').next().is_some_and(|s| s.contains('.')) => {
            return StatusCode::NOT_FOUND.into_response();
        }
        _ => (
            "index.html",
            asset("index.html").expect("build.rs embeds index.html"),
        ),
    };
    let cache = if is_hashed(name) {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    (
        [
            (header::CONTENT_TYPE, content_type(name)),
            (header::CACHE_CONTROL, cache),
        ],
        body,
    )
        .into_response()
}

/// By extension, for the file types trunk emits.
pub fn content_type(path: &str) -> &'static str {
    match path.rsplit_once('.').map(|(_, ext)| ext) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("css") => "text/css; charset=utf-8",
        Some("webmanifest") => "application/manifest+json",
        Some("json") => "application/json",
        Some("png") => "image/png",
        Some("woff2") => "font/woff2",
        Some("txt") => "text/plain; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        _ => "application/octet-stream",
    }
}

/// trunk's filehash names: `name-<hex>.ext` and `name-<hex>_bg.wasm`. Fonts are named the
/// same way (`scripts/build-fonts.sh`). Same rule as `sw.js`.
fn is_hashed(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path);
    let Some((stem, _ext)) = file.rsplit_once('.') else {
        return false;
    };
    let stem = stem.strip_suffix("_bg").unwrap_or(stem);
    stem.rsplit_once('-').is_some_and(|(_, h)| {
        (12..=16).contains(&h.len()) && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// `GET /api/me`: `{"ok": true}` with a valid session cookie, else `401` JSON.
pub async fn me(State(state): State<AppState>, headers: HeaderMap) -> Response {
    match auth::has_valid_session(&state, &headers).await {
        Ok(true) => axum::Json(serde_json::json!({ "ok": true })).into_response(),
        Ok(false) => (
            StatusCode::UNAUTHORIZED,
            axum::Json(serde_json::json!({ "ok": false, "error": "unauthorized" })),
        )
            .into_response(),
        Err(resp) => resp,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashed_names() {
        assert!(is_hashed("keiko-web-e26359afef121f4.js"));
        assert!(is_hashed("keiko-web-f8a1c3055c8c30c5_bg.wasm"));
        assert!(is_hashed("app-36f73929ab9f8248.css"));
        assert!(is_hashed("fonts/kaisei-tokumin-4c0f5e9712899e19.woff2"));
        assert!(!is_hashed("index.html"));
        assert!(!is_hashed("sw.js"));
        assert!(!is_hashed("icons/icon-192.png"));
    }

    #[test]
    fn embeds_shell_and_service_worker() {
        assert!(asset("index.html").is_some());
        assert!(asset("sw.js").is_some());
        assert!(asset("manifest.webmanifest").is_some());
    }
}
