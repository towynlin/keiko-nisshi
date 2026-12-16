//! Root component and client-side routes. Add a page: a module in `pages/`, then a `<Route>` here.

use leptos::prelude::*;
use leptos_router::components::{Route, Router, Routes};
use leptos_router::path;

use crate::components::sync_status::SyncStatus;
use crate::pages;
use crate::requirements::Requirements;
use crate::store::Store;

#[component]
pub fn App() -> impl IntoView {
    Store::provide();
    Requirements::provide();
    view! {
        <Router base="/app">
            <header class="top">
                <a href="/app/">"Keiko"</a>
                <SyncStatus/>
            </header>
            <main>
                <Routes fallback=pages::not_found::NotFound>
                    <Route path=path!("/") view=pages::home::Home/>
                    <Route path=path!("/glossary") view=pages::glossary::Glossary/>
                    <Route path=path!("/ranks") view=pages::ranks::Ranks/>
                    <Route path=path!("/backfill") view=pages::backfill::Backfill/>
                    <Route path=path!("/settings/organization") view=pages::organization::Organization/>
                </Routes>
            </main>
        </Router>
    }
}
