//! The bottom navigation bar.

use leptos::prelude::*;
use leptos_router::hooks::use_location;

/// Path, label, and other paths that belong to it.
const ITEMS: [(&str, &str, &[&str]); 4] = [
    ("/app/", "Home", &["/app", "/app/settings/notifications"]),
    ("/app/log", "Log", &[]),
    (
        "/app/ranks",
        "Ranks",
        &["/app/backfill", "/app/settings/organization"],
    ),
    ("/app/glossary", "Glossary", &[]),
];

#[component]
pub fn Nav() -> impl IntoView {
    let path = use_location().pathname;
    view! {
        <nav class="nav">
            {ITEMS.map(|(href, label, within)| {
                let current = move || path.with(|p| {
                    if p == href {
                        Some("page")
                    } else {
                        within.contains(&p.as_str()).then_some("true")
                    }
                });
                view! { <a href=href aria-current=current>{label}</a> }
            }).collect_view()}
        </nav>
    }
}
