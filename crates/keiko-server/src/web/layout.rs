//! The shared page shell.

use maud::{DOCTYPE, html};

pub type Markup = maud::Html;

/// A full HTML document with `title` and `body`.
pub fn page(title: &str, body: Markup) -> Markup {
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width";
                title { (title) }
            }
            body { (body) }
        }
    }
}
