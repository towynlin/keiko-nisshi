//! `/app/write/{session_id}`: one question for a session, plus one thing to work
//! on next time (DESIGN §2).
//!
//! - **Store:** the session is on this device. Reads and writes go through the
//!   store, so it works offline. The question is the saved reflection's, else
//!   the cached one, else the server's; offline with none, a local pick.
//! - **Link:** opened from the Leave notification (`?exp=…&sig=…`) and signed
//!   out, or the session isn't on this device. Reads and saves go straight to
//!   `/api/sessions/{id}/write` with the link; online only. No cookie is set.
//!
//! Server-created sessions (check-ins) arrive on the next pull, so the page
//! syncs on load and waits for that sync before giving up on the store.

use std::time::Duration;

use keiko_core::sync::{DojoRow, EntryRow, HOME_DOJO_ID, SessionRow};
use keiko_core::{EntryKind, Question, SessionType};
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::hooks::{use_params_map, use_query_map};

use crate::api::{self, WriteError};
use crate::prompts::{question, use_prompts};
use crate::store::{Store, SyncState, use_store};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Wait,
    Store,
    Link,
    /// Not on this device and no link to fetch it with.
    Missing,
}

#[component]
pub fn Write() -> impl IntoView {
    let params = use_params_map();
    let query = use_query_map();
    move || {
        let id = params.with(|p| p.get("session_id").unwrap_or_default());
        let link = query.with(|q| match (q.get("exp"), q.get("sig")) {
            (Some(e), Some(s))
                if e.parse::<i64>().is_ok() && s.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                format!("exp={e}&sig={s}")
            }
            _ => String::new(),
        });
        view! { <WriteFor id link/> }
    }
}

#[component]
fn WriteFor(id: String, link: String) -> impl IntoView {
    let store = use_store();
    store.sync_now();
    // The sync started above has run (or 10 s passed).
    let saw_sync = RwSignal::new(false);
    let waited = RwSignal::new(false);
    set_timeout(move || waited.set(true), Duration::from_secs(10));
    Effect::new(move |_| {
        if store.state() == SyncState::Syncing {
            saw_sync.set(true);
        }
    });
    let mode = RwSignal::new(Mode::Wait);
    let (mid, mlink) = (id.clone(), link.clone());
    Effect::new(move |_| {
        let current = mode.get_untracked();
        if matches!(current, Mode::Store | Mode::Link) {
            return; // Sticky, so a later sync doesn't drop a draft.
        }
        let state = store.state();
        let has_link = !mlink.is_empty();
        let next = if !store.ready() {
            Mode::Wait
        } else if has_link && state == SyncState::SignedOut {
            Mode::Link
        } else if store.get::<SessionRow>(&mid).is_some() {
            Mode::Store
        } else if !(saw_sync.get() && !matches!(state, SyncState::Syncing | SyncState::Loading))
            && !waited.get()
        {
            Mode::Wait
        } else if has_link {
            Mode::Link
        } else {
            Mode::Missing
        };
        if next != current {
            mode.set(next);
        }
    });
    move || match mode.get() {
        Mode::Wait => view! { <p class="meta">"Loading…"</p> }.into_any(),
        Mode::Store => view! { <StoreWrite id=id.clone() link=link.clone()/> }.into_any(),
        Mode::Link => view! { <LinkWrite id=id.clone() link=link.clone()/> }.into_any(),
        Mode::Missing => {
            let msg = match store.state() {
                SyncState::Offline => {
                    "This session isn't on this device yet, and you're offline. Open it again when you're online."
                }
                SyncState::SignedOut => "Sign in to see this session.",
                _ => "Session not found.",
            };
            view! { <p class="warn">{msg}</p> <p><a href="/app/">"Home"</a></p> }.into_any()
        }
    }
}

/// `Friday 18 December 2026 · Home dōjō`.
fn meta(local_date: &str, dojo: &str) -> String {
    let date = local_date.parse::<jiff::civil::Date>().map_or_else(
        |_| local_date.to_owned(),
        |d| d.strftime("%A %-d %B %Y").to_string(),
    );
    format!("{date} · {dojo}")
}

/// The session's entry of `kind`, if any.
fn entry(store: Store, session_id: &str, kind: EntryKind) -> Option<EntryRow> {
    store
        .list::<EntryRow>()
        .into_iter()
        .filter(|e| e.session_id.as_deref() == Some(session_id) && e.kind == kind)
        .min_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)))
}

#[component]
fn StoreWrite(id: String, link: String) -> impl IntoView {
    let store = use_store();
    let prompts = use_prompts();
    let sid = id.clone();
    let session = Memo::new(move |_| store.get::<SessionRow>(&sid));
    let dojo = Memo::new(move |_| {
        let s = session.get()?;
        let name = store
            .get::<DojoRow>(&s.dojo_id)
            .map(|d| d.name)
            .unwrap_or_else(|| {
                if s.dojo_id == HOME_DOJO_ID {
                    "Home dōjō".into()
                } else {
                    s.dojo_id.clone()
                }
            });
        Some(meta(&s.local_date, &name))
    });
    let (refl, intent) = (
        entry(store, &id, EntryKind::Reflection),
        entry(store, &id, EntryKind::Intention),
    );
    let reflection = RwSignal::new(refl.as_ref().map(|e| e.body.clone()).unwrap_or_default());
    let intention = RwSignal::new(intent.map(|e| e.body).unwrap_or_default());
    let status = RwSignal::new(None::<(bool, String)>);

    // Resolve the question once.
    let q = RwSignal::new(None::<&'static Question>);
    let known = refl
        .and_then(|e| e.prompt_key)
        .and_then(|k| question(&k))
        .or_else(|| prompts.get(&id));
    match known {
        Some(k) => q.set(Some(k)),
        None => {
            let (id, link) = (id.clone(), link.clone());
            spawn_local(async move {
                let picked = match api::write_page(&id, &link).await {
                    Ok(p) => {
                        question(&p.prompt_key).inspect(|_| prompts.remember(&id, &p.prompt_key))
                    }
                    Err(e) => {
                        leptos::logging::warn!("write prompt: {e}");
                        None
                    }
                };
                let picked = picked.unwrap_or_else(|| {
                    let t = session
                        .get_untracked()
                        .map_or(SessionType::Class, |s| s.session_type);
                    prompts.pick(t)
                });
                q.set(Some(picked));
            });
        }
    }

    let save = Callback::new(move |()| {
        let Some(question) = q.get_untracked() else {
            return;
        };
        let result = [
            (
                EntryKind::Reflection,
                reflection.get_untracked(),
                Some(question.key),
            ),
            (EntryKind::Intention, intention.get_untracked(), None),
        ]
        .into_iter()
        .try_for_each(|(kind, text, key)| {
            let text = text.trim();
            let existing = entry(store, &id, kind);
            match (existing, text.is_empty()) {
                (None, true) => Ok(()),
                (Some(e), true) => store.delete::<EntryRow>(&e.id),
                (existing, false) => {
                    let (eid, created_at) = existing
                        .map(|e| (e.id, e.created_at))
                        .unwrap_or_else(|| (Store::new_id(), Store::now()));
                    store.put(EntryRow {
                        id: eid,
                        session_id: Some(id.clone()),
                        prompt_key: key.map(str::to_owned),
                        kind,
                        body: text.to_owned(),
                        created_at,
                        updated_at: String::new(),
                        deleted: false,
                    })
                }
            }
        });
        status.set(Some(match result {
            Ok(()) => (true, "Saved.".to_owned()),
            Err(e) => (false, e.to_string()),
        }));
    });

    move || match (session.get(), q.get()) {
        (None, _) => view! { <p class="warn">"This session was deleted."</p> }.into_any(),
        (Some(_), None) => view! { <p class="meta">"Loading…"</p> }.into_any(),
        (Some(_), Some(question)) => view! {
            <WriteForm
                meta=dojo.get().unwrap_or_default()
                question=question.text.to_owned()
                reflection
                intention
                status
                on_save=save
            />
        }
        .into_any(),
    }
}

#[component]
fn LinkWrite(id: String, link: String) -> impl IntoView {
    let (rid, rlink) = (id.clone(), link.clone());
    let page = LocalResource::new(move || {
        let (id, link) = (rid.clone(), rlink.clone());
        async move { api::write_page(&id, &link).await }
    });
    let reflection = RwSignal::new(String::new());
    let intention = RwSignal::new(String::new());
    let status = RwSignal::new(None::<(bool, String)>);
    let saving = RwSignal::new(false);
    let save = Callback::new(move |()| {
        if saving.get_untracked() {
            return;
        }
        saving.set(true);
        let (id, link) = (id.clone(), link.clone());
        spawn_local(async move {
            let r = api::save_write(
                &id,
                &link,
                &reflection.get_untracked(),
                &intention.get_untracked(),
            )
            .await;
            status.set(Some(match r {
                Ok(()) => (true, "Saved.".to_owned()),
                Err(WriteError::Network(_)) => {
                    (false, "Not saved: you're offline. Your text is still here; try again when you're online.".to_owned())
                }
                Err(e) => (false, format!("Not saved: {e}.")),
            }));
            saving.set(false);
        });
    });
    view! {
        <Suspense fallback=|| view! { <p class="meta">"Loading…"</p> }>
            {move || page.get().map(|r| match r {
                Ok(p) => {
                    reflection.set(p.reflection.clone());
                    intention.set(p.intention.clone());
                    view! {
                        <WriteForm
                            meta=meta(&p.local_date, &p.dojo)
                            question=p.question.clone()
                            reflection
                            intention
                            status
                            on_save=save
                        />
                    }
                    .into_any()
                }
                Err(WriteError::Network(_)) => view! {
                    <p class="warn">"You're offline. Open this link again when you're online."</p>
                }
                .into_any(),
                Err(WriteError::Denied) => view! {
                    <p class="warn">"This link has expired or isn't valid. " <a href="/login" rel="external">"Sign in"</a> " to write."</p>
                }
                .into_any(),
                Err(e) => view! { <p class="warn">{e.to_string()}</p> }.into_any(),
            })}
        </Suspense>
    }
}

#[component]
fn WriteForm(
    meta: String,
    question: String,
    reflection: RwSignal<String>,
    intention: RwSignal<String>,
    status: RwSignal<Option<(bool, String)>>,
    on_save: Callback<()>,
) -> impl IntoView {
    let submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        on_save.run(());
    };
    view! {
        <p class="meta">{meta}</p>
        <form class="write" on:submit=submit>
            <label for="reflection"><strong>{question}</strong></label>
            <textarea id="reflection" rows="6" bind:value=reflection></textarea>
            <label for="intention">"One thing to work on next time"</label>
            <textarea id="intention" class="small" rows="2" bind:value=intention></textarea>
            <button type="submit">"Save"</button>
        </form>
        {move || status.get().map(|(ok, m)| view! {
            <p class=if ok { "" } else { "warn" }>{m}</p>
            {(ok && !intention.with(|i| i.trim().is_empty())).then(|| view! {
                <p>"Next time: " {intention.get_untracked().trim().to_owned()}</p>
            })}
            {ok.then(|| view! { <p><a href="/app/">"Home"</a></p> })}
        })}
    }
}
