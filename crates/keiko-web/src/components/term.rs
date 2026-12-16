//! `<Term key="ikkyo"/>`: a glossary term in romaji; tap for kanji, reading and gloss (DESIGN §2.5).

use std::sync::atomic::{AtomicUsize, Ordering};

use leptos::prelude::*;

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

/// Renders the term's romaji as a toggle button. Expanded, it shows `<ruby>` kanji
/// with the kana reading, then the English. Unknown keys render as plain text and
/// log a console warning.
#[component]
pub fn Term(#[prop(into)] key: String) -> impl IntoView {
    let Some(t) = keiko_core::term(&key) else {
        leptos::logging::warn!("unknown glossary term {key:?}");
        return view! { <span class="term">{key}</span> }.into_any();
    };
    let id = format!("term-{}", NEXT_ID.fetch_add(1, Ordering::Relaxed));
    let open = RwSignal::new(false);
    view! {
        <span class="term">
            <button
                type="button"
                class="term-toggle"
                aria-expanded=move || open.get().to_string()
                aria-controls=id.clone()
                on:click=move |_| open.update(|o| *o = !*o)
            >
                {t.romaji}
            </button>
            <span id=id class="term-detail" hidden=move || !open.get()>
                " "
                <Reading term=t/>
                " "
                <span class="term-gloss">{t.english}</span>
            </span>
        </span>
    }
    .into_any()
}

/// Kanji with a kana `<ruby>` reading, or just the kana for kana-only terms.
#[component]
pub fn Reading(term: &'static keiko_core::Term) -> impl IntoView {
    if term.kanji == term.kana {
        view! { <span lang="ja">{term.kana}</span> }.into_any()
    } else {
        view! {
            <ruby lang="ja">
                {term.kanji}<rp>"("</rp><rt>{term.kana}</rt><rp>")"</rp>
            </ruby>
        }
        .into_any()
    }
}

/// Glossary key for a training type (DESIGN §4).
pub fn session_type_key(t: keiko_core::SessionType) -> &'static str {
    match t {
        keiko_core::SessionType::Class => "tsujo-geiko",
        keiko_core::SessionType::Seminar => "koshukai",
        keiko_core::SessionType::Visit => "degeiko",
    }
}
