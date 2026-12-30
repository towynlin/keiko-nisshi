//! `/app/glossary`: every term, filtered by a macron-insensitive search.

use leptos::prelude::*;

use crate::components::term::{Reading, Term};

#[component]
pub fn Glossary() -> impl IntoView {
    let query = RwSignal::new(String::new());
    let hits = move || keiko_core::search(&query.get()).collect::<Vec<_>>();
    view! {
        <header class="band">
            <h1>"Glossary"</h1>
            <label class="search">
                "Search "
                <input type="search" autocomplete="off" bind:value=query/>
            </label>
        </header>
        <div class="page">
        <p class="meta">"Elsewhere, tap a term like " <Term key="ikkyo"/> " to see its kanji, reading and meaning."</p>
        <dl class="glossary">
            {move || {
                hits()
                    .into_iter()
                    .map(|t| {
                        // Too wide to sit beside the text.
                        let long = t.kanji.chars().count() > 4;
                        view! {
                            <div class="entry" class:long=long>
                                <dt><Reading term=t/> " " <span class="romaji">{t.romaji}</span></dt>
                                <dd>
                                    {t.english}
                                    {t.notes.map(|n| view! { <span class="meta">" — " {n}</span> })}
                                </dd>
                            </div>
                        }
                    })
                    .collect_view()
            }}
        </dl>
        <Show when=move || hits().is_empty()>
            <p class="meta">"No matches."</p>
        </Show>
        </div>
    }
}
