//! Fallback for unknown `/app/*` routes.

use leptos::prelude::*;

#[component]
pub fn NotFound() -> impl IntoView {
    view! {
        <h1>"Not found"</h1>
        <p><a href="/app/">"Home"</a></p>
    }
}
