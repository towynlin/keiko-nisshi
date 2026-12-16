//! `/app/`: placeholder home.

use leptos::prelude::*;

use crate::api;

#[component]
pub fn Home() -> impl IntoView {
    let me = LocalResource::new(api::signed_in);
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
        <p><a href="/app/glossary">"Glossary"</a></p>
    }
}
