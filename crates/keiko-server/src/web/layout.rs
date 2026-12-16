//! The shared page shell and `/style.css`.

use axum::http::header;
use axum::response::IntoResponse;
use maud::{DOCTYPE, html};

/// Rendered, escaped HTML (`maud::Html`).
pub type Markup = maud::Html;

const STYLE: &str = "\
body{font:1.0625rem/1.5 system-ui,sans-serif;max-width:36rem;margin:0 auto;padding:1rem}
textarea,input,button{font:inherit;box-sizing:border-box;width:100%}
textarea{display:block;margin:.25rem 0 1rem}
textarea.small{min-height:3.5rem}
button{padding:.6rem;margin-top:.5rem}
.meta{color:#555}
";

/// A full HTML document with `title` and `body`, linking `/style.css`.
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
            body { (body) }
        }
    }
}

/// `GET /style.css`.
pub async fn style() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], STYLE)
}
