//! The embedded PWA under `/app/` and `GET /api/me`, over PQ TLS.

mod common;

use common::{LOGIN_TOKEN, ORIGIN, Server, request, start};
use keiko_server::tls::AcmeChallenge;
use keiko_server::web_app::{ASSETS, content_type};

fn header<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

async fn get(s: &Server, path: &str, extra: &str) -> (u16, String, String) {
    request(s, &format!("GET {path} HTTP/1.1{extra}"), "").await
}

/// `HEAD`, for binary assets (`request` reads the body as UTF-8).
async fn head(s: &Server, path: &str) -> (u16, String) {
    let (status, headers, _) = request(s, &format!("HEAD {path} HTTP/1.1"), "").await;
    (status, headers)
}

fn shell() -> &'static str {
    let (_, body) = ASSETS.iter().find(|(p, _)| *p == "index.html").unwrap();
    std::str::from_utf8(body).unwrap()
}

#[tokio::test]
async fn app_paths_return_the_shell() {
    let s = start(AcmeChallenge::Disabled).await;
    for path in ["/app/", "/app/anything", "/app/deep/route"] {
        let (status, headers, body) = get(&s, path, "").await;
        assert_eq!(status, 200, "{path}");
        assert_eq!(
            header(&headers, "content-type"),
            Some("text/html; charset=utf-8")
        );
        assert_eq!(header(&headers, "cache-control"), Some("no-cache"));
        assert_eq!(body, shell(), "{path}");
        let csp = header(&headers, "content-security-policy").unwrap();
        assert_eq!(
            csp,
            "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'"
        );
    }
    let (status, headers, _) = get(&s, "/app", "").await;
    assert_eq!(status, 308);
    assert_eq!(header(&headers, "location"), Some("/app/"));
    let (status, _, _) = get(&s, "/app/missing.js", "").await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn csp_is_loosened_only_under_app() {
    let s = start(AcmeChallenge::Disabled).await;
    for path in ["/", "/login", "/style.css", "/api/me"] {
        let (_, headers, _) = get(&s, path, "").await;
        assert_eq!(
            header(&headers, "content-security-policy"),
            Some("default-src 'self'"),
            "{path}"
        );
    }
}

#[tokio::test]
async fn assets_have_content_types() {
    assert_eq!(content_type("x_bg.wasm"), "application/wasm");
    assert_eq!(content_type("x.js"), "text/javascript; charset=utf-8");
    assert_eq!(
        content_type("manifest.webmanifest"),
        "application/manifest+json"
    );
    assert_eq!(content_type("x.woff2"), "font/woff2");
    let s = start(AcmeChallenge::Disabled).await;
    for (path, bytes) in ASSETS {
        let (status, headers) = head(&s, &format!("/app/{path}")).await;
        assert_eq!(status, 200, "{path}");
        assert_eq!(header(&headers, "content-type"), Some(content_type(path)));
        assert_eq!(
            header(&headers, "content-length"),
            Some(bytes.len().to_string().as_str()),
            "{path}"
        );
        assert_eq!(header(&headers, "x-content-type-options"), Some("nosniff"));
    }
    for path in [
        "sw.js",
        "boot.js",
        "manifest.webmanifest",
        "icons/icon-192.png",
    ] {
        assert!(ASSETS.iter().any(|(p, _)| *p == path), "{path} embedded");
    }
    for (path, _) in ASSETS.iter().filter(|(p, _)| p.ends_with(".wasm")) {
        assert_eq!(content_type(path), "application/wasm");
        let (_, headers) = head(&s, &format!("/app/{path}")).await;
        assert_eq!(
            header(&headers, "cache-control"),
            Some("public, max-age=31536000, immutable")
        );
    }
}

/// `/style.css` and the app share `fonts.css`; every font it names is embedded and cached forever.
#[tokio::test]
async fn fonts_are_embedded_and_immutable() {
    let s = start(AcmeChallenge::Disabled).await;
    let (status, _, css) = get(&s, "/style.css", "").await;
    assert_eq!(status, 200);
    let fonts: Vec<&str> = css
        .split("url(")
        .skip(1)
        .map(|u| u.split(')').next().unwrap())
        .collect();
    assert!(!fonts.is_empty());
    for path in fonts {
        let (status, headers) = head(&s, path).await;
        assert_eq!(status, 200, "{path}: run scripts/build-fonts.sh");
        assert_eq!(
            header(&headers, "cache-control"),
            Some("public, max-age=31536000, immutable")
        );
    }
}

#[tokio::test]
async fn api_me_needs_a_session() {
    let s = start(AcmeChallenge::Disabled).await;
    let (status, headers, body) = get(&s, "/api/me", "").await;
    assert_eq!(status, 401);
    assert_eq!(header(&headers, "content-type"), Some("application/json"));
    assert_eq!(body, r#"{"error":"unauthorized","ok":false}"#);
    let (status, _, _) = get(&s, "/api/me", "\r\nCookie: __Host-keiko_session=bogus").await;
    assert_eq!(status, 401);

    let (status, headers, _) = request(
        &s,
        &format!(
            "POST /login HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\nOrigin: {ORIGIN}"
        ),
        &format!("token={LOGIN_TOKEN}"),
    )
    .await;
    assert_eq!(status, 303);
    let cookie = header(&headers, "set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let (status, _, body) = get(&s, "/api/me", &format!("\r\nCookie: {cookie}")).await;
    assert_eq!(status, 200);
    assert_eq!(body, r#"{"ok":true}"#);
}
