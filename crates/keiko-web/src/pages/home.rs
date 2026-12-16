//! `/app/`: placeholder home.

use keiko_core::sync::{HOME_DOJO_ID, SessionRow};
use keiko_core::{SessionType, Source};
use leptos::prelude::*;

use crate::api;
use crate::store::{Store, use_store};

/// Today in the browser's time zone, `YYYY-MM-DD`.
fn today() -> String {
    let d = js_sys::Date::new_0();
    format!(
        "{:04}-{:02}-{:02}",
        d.get_full_year(),
        d.get_month() + 1,
        d.get_date()
    )
}

#[component]
pub fn Home() -> impl IntoView {
    let me = LocalResource::new(api::signed_in);
    let store = use_store();
    let error = RwSignal::new(None::<String>);
    let log = move |_| {
        let row = SessionRow {
            id: Store::new_id(),
            dojo_id: HOME_DOJO_ID.into(),
            event_id: None,
            session_type: SessionType::Class,
            instructor: None,
            local_date: today(),
            source: Source::Manual,
            started_at: None,
            ended_at: None,
            updated_at: String::new(),
            deleted: false,
        };
        error.set(store.put(row).err().map(|e| e.to_string()));
    };
    view! {
        <h1>"稽古日誌"</h1>
        <Suspense fallback=|| view! { <p class="meta">"…"</p> }>
            {move || {
                me.get()
                    .map(|r| match r {
                        Ok(true) => view! { <p>"Signed in."</p> }.into_any(),
                        Ok(false) => view! { <p><a href="/login" rel="external">"Sign in"</a></p> }.into_any(),
                        Err(e) => view! { <p class="meta">"Offline or unavailable: " {e}</p> }.into_any(),
                    })
            }}
        </Suspense>
        <p>
            {move || format!("{} sessions on this device. ", store.list::<SessionRow>().len())}
            <button class="link" disabled=move || !store.ready() on:click=log>"Log a class today"</button>
        </p>
        {move || error.get().map(|e| view! { <p class="warn">{e}</p> })}
        <p><a href="/app/ranks">"Ranks"</a> " · " <a href="/app/glossary">"Glossary"</a></p>
    }
}
