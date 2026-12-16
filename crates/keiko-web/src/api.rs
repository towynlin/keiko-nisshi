//! JSON calls to keiko-server. Same origin, so the session cookie goes along.

use gloo_net::http::Request;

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
