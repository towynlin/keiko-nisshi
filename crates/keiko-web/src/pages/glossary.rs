//! `/app/glossary`: every term, filtered by a macron-insensitive search.

use leptos::prelude::*;

use crate::components::term::{Reading, Term};

#[component]
pub fn Glossary() -> impl IntoView {
    let query = RwSignal::new(String::new());
    let hits = move || keiko_core::search(&query.get()).collect::<Vec<_>>();
    view! {
        <h1>"Glossary"</h1>
        <p class="meta">"Tap a term like " <Term key="ikkyo"/> " to see its kanji, reading and meaning."</p>
        <label class="search">
            "Search "
            <input type="search" autocomplete="off" bind:value=query/>
        </label>
        <dl class="glossary">
            {move || {
                hits()
                    .into_iter()
                    .map(|t| {
                        view! {
                            <dt>{t.romaji} " " <Reading term=t/></dt>
                            <dd>
                                {t.english}
                                {t.notes.map(|n| view! { <span class="meta">" — " {n}</span> })}
                            </dd>
                        }
                    })
                    .collect_view()
            }}
        </dl>
        <Show when=move || hits().is_empty()>
            <p class="meta">"No matches."</p>
        </Show>
    }
}
