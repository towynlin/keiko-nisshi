//! Root component and client-side routes. Add a page: a module in `pages/`, then a `<Route>` here.

use leptos::prelude::*;
use leptos_router::components::{Route, Router, Routes};
use leptos_router::path;

use crate::components::sync_status::SyncStatus;
use crate::pages;
use crate::prompts::Prompts;
use crate::push;
use crate::requirements::Requirements;
use crate::store::Store;

#[component]
pub fn App() -> impl IntoView {
    Store::provide();
    Requirements::provide();
    Prompts::provide();
    push::keep_registered();
    view! {
        <Router base="/app">
            <header class="top">
                <nav class="nav">
                    <a href="/app/">"Home"</a>
                    <a href="/app/log">"Log"</a>
                    <a href="/app/ranks">"Ranks"</a>
                    <a href="/app/glossary">"Glossary"</a>
                    <a href="/passkeys" rel="external">"Passkeys"</a>
                </nav>
                <SyncStatus/>
            </header>
            <main>
                <Routes fallback=pages::not_found::NotFound>
                    <Route path=path!("/") view=pages::home::Home/>
                    <Route path=path!("/log") view=pages::log::Log/>
                    <Route path=path!("/write/:session_id") view=pages::write::Write/>
                    <Route path=path!("/glossary") view=pages::glossary::Glossary/>
                    <Route path=path!("/ranks") view=pages::ranks::Ranks/>
                    <Route path=path!("/backfill") view=pages::backfill::Backfill/>
                    <Route path=path!("/settings/organization") view=pages::organization::Organization/>
                    <Route path=path!("/settings/notifications") view=pages::notifications::Notifications/>
                </Routes>
            </main>
        </Router>
    }
}
