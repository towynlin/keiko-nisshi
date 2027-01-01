//! `/app/`: progress, last intention, recent sessions, and "Log practice".

use std::collections::{HashMap, HashSet};

use keiko_core::EntryKind;
use keiko_core::sync::{DojoRow, EntryRow, EventRow, HOME_DOJO_ID, SessionRow};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::components::progress::ProgressCard;
use crate::components::term::{Term, session_type_key};
use crate::dates;
use crate::push;
use crate::store::use_store;

/// How many recent sessions to list.
const RECENT: usize = 14;

#[component]
pub fn Home() -> impl IntoView {
    let store = use_store();
    let intention = Memo::new(move |_| {
        let live: HashSet<String> = store
            .list::<SessionRow>()
            .into_iter()
            .map(|s| s.id)
            .collect();
        store
            .list::<EntryRow>()
            .into_iter()
            .filter(|e| e.kind == EntryKind::Intention)
            .filter(|e| e.session_id.as_ref().is_none_or(|s| live.contains(s)))
            .max_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)))
            .map(|e| e.body)
    });
    let recent = Memo::new(move |_| {
        let mut v = store.list::<SessionRow>();
        v.sort_by(|a, b| b.local_date.cmp(&a.local_date).then(b.id.cmp(&a.id)));
        v.truncate(RECENT);
        v
    });
    let reflected = Memo::new(move |_| {
        store
            .list::<EntryRow>()
            .into_iter()
            .filter(|e| e.kind == EntryKind::Reflection)
            .filter_map(|e| e.session_id)
            .collect::<HashSet<String>>()
    });
    let names = Memo::new(move |_| {
        let mut m: HashMap<String, String> = store
            .list::<DojoRow>()
            .into_iter()
            .map(|d| (d.id, d.name))
            .collect();
        m.entry(HOME_DOJO_ID.into())
            .or_insert_with(|| "Home dōjō".into());
        m
    });
    let today = Memo::new(move |_| dates::today(&store.list::<DojoRow>()));
    let events = Memo::new(move |_| {
        store
            .list::<EventRow>()
            .into_iter()
            .map(|e| (e.id, e.name))
            .collect::<HashMap<String, String>>()
    });
    let no_reminder = RwSignal::new(false);
    spawn_local(async move { no_reminder.set(push::missing().await) });
    let dismiss = move |_| {
        push::dismiss();
        no_reminder.set(false);
    };
    view! {
        <header class="band">
            <h1 class="visually-hidden">"Home"</h1>
            <ProgressCard/>
        </header>
        <div class="page">
        {move || intention.get().map(|i| view! {
            <section class="intention"><h2>"Next time"</h2><p>{i}</p></section>
        })}
        <Show when=move || no_reminder.get()>
            <p class="warn">
                "Reminders after class are off here. "
                <a href="/app/settings/notifications">"Turn on"</a> " "
                <button type="button" class="link" on:click=dismiss>"No thanks"</button>
            </p>
        </Show>
        <p><a class="button" href="/app/log">"Log practice"</a></p>
        <h2 class="visually-hidden">"Recent"</h2>
        <Show when=move || store.ready() && recent.with(Vec::is_empty)>
            <p class="meta">"No sessions yet."</p>
        </Show>
        <ul class="rows">
            {move || recent.get().into_iter().map(|s| {
                let dojo = names.with(|m| m.get(&s.dojo_id).cloned().unwrap_or_else(|| s.dojo_id.clone()));
                let event = s.event_id.as_ref().and_then(|e| events.with(|m| m.get(e).cloned()));
                let written = reflected.with(|r| r.contains(&s.id));
                view! {
                    <li class="session">
                        <time datetime=s.local_date.clone()>{dates::short(&s.local_date, today.get())}</time>
                        <span>
                            <Term key=session_type_key(s.session_type)/> " "
                            <span class="meta">
                                {dojo} {event.map(|e| format!(" · {e}"))} " · " {s.source.as_str()}
                            </span>
                        </span>
                        <a href=format!("/app/write/{}", s.id)>{if written { "Edit" } else { "Write" }}</a>
                    </li>
                }
            }).collect_view()}
        </ul>
        <p class="meta links">
            <a href="/app/settings/notifications">"Notifications"</a>
            <a href="/passkeys" rel="external">"Passkeys"</a>
        </p>
        </div>
    }
}
