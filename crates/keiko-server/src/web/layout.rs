//! The shared page shell and `/style.css`.

use axum::http::header;
use axum::response::IntoResponse;
use maud::{DOCTYPE, html};

/// Rendered, escaped HTML (`maud::Html`).
pub type Markup = maud::Html;

/// The web app's own stylesheets, so these pages match it.
const STYLE: &str = concat!(
    include_str!("../../../keiko-web/fonts.css"),
    include_str!("../../../keiko-web/app.css"),
);

/// A full HTML document linking `/style.css`: `title` in the header, then `body`.
pub fn page(title: &str, body: Markup) -> Markup {
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                title { (title) }
                link rel="stylesheet" href="/style.css";
            }
            body {
                header.top { a.wordmark href="/app/" lang="ja" aria-label="稽古日誌, home" { "稽古日誌" } }
                main {
                    header.band { h1 { (title) } }
                    div.page { (body) }
                }
            }
        }
    }
}

/// `GET /style.css`.
pub async fn style() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], STYLE)
}
