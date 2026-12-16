//! Root component and client-side routes. Add a page: a module in `pages/`, then a `<Route>` here.

use leptos::prelude::*;
use leptos_router::components::{Route, Router, Routes};
use leptos_router::path;

use crate::pages;

#[component]
pub fn App() -> impl IntoView {
    view! {
        <Router base="/app">
            <main>
                <Routes fallback=pages::not_found::NotFound>
                    <Route path=path!("/") view=pages::home::Home/>
                    <Route path=path!("/glossary") view=pages::glossary::Glossary/>
                </Routes>
            </main>
        </Router>
    }
}
