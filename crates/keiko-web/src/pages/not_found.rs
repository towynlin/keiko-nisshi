//! Fallback for unknown `/app/*` routes.

use leptos::prelude::*;

#[component]
pub fn NotFound() -> impl IntoView {
    view! {
        <header class="band"><h1>"Not found"</h1></header>
        <div class="page"><p><a href="/app/">"Home"</a></p></div>
    }
}
