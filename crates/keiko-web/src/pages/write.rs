//! `/app/write/{session_id}`: notes for a session, one thing to work on next
//! time, and optionally the instructor (DESIGN §2).
//!
//! - **Store:** the session is on this device. Reads and writes go through the
//!   store, so it works offline.
//! - **Link:** opened from the Leave notification (`?exp=…&sig=…`) and signed
//!   out, or the session isn't on this device. Reads and saves go straight to
//!   `/api/sessions/{id}/write` with the link; online only. No cookie is set.
//!
//! Server-created sessions (check-ins) arrive on the next pull, so the page
//! syncs on load and waits for that sync before giving up on the store.

use std::time::Duration;

use keiko_core::EntryKind;
use keiko_core::sync::{DojoRow, EntryRow, HOME_DOJO_ID, SessionRow};
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::NavigateOptions;
use leptos_router::hooks::{use_location, use_navigate, use_params_map, use_query_map};
use web_sys::VisibilityState;

use crate::api::{self, WriteError};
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

/// `/app/write/latest`, where a reminder's tap lands: on to the session it was about.
/// The push itself can't name it (ADR 0005). Home if there's none, or it can't be fetched.
#[component]
pub fn Latest() -> impl IntoView {
    let navigate = use_navigate();
    spawn_local(async move {
        if let Ok(Some(notice)) = api::push_notice().await {
            let id = notice.session_id;
            mark_opened(&id);
            let options = NavigateOptions {
                replace: true,
                ..Default::default()
            };
            navigate(&format!("/write/{id}"), options);
        } else {
            // The router would go to `/app`, outside the service worker's scope.
            let _ = window().location().replace("/app/");
        }
    });
    view! { <Message><p class="meta">"Loading…"</p></Message> }
}

/// `localStorage` key: the session of the last reminder this device opened on.
const OPENED: &str = "keiko-reminder-opened";

/// Pages with nothing typed to lose.
const LEAVABLE: [&str; 4] = [
    "/app",
    "/app/",
    "/app/glossary",
    "/app/settings/notifications",
];

fn storage() -> Option<web_sys::Storage> {
    window().local_storage().ok().flatten()
}

fn mark_opened(session_id: &str) {
    if let Some(s) = storage() {
        let _ = s.set_item(OPENED, session_id);
    }
}

fn opened(session_id: &str) -> bool {
    storage()
        .and_then(|s| s.get_item(OPENED).ok().flatten())
        .is_some_and(|o| o == session_id)
}

/// A tap doesn't always follow the reminder's link: iOS may only bring the running app to
/// the front. So when the app opens or comes back while a reminder is waiting, go to its
/// session, once. Renders nothing; put it inside the router.
#[component]
pub fn ResumeReminder() -> impl IntoView {
    let path = use_location().pathname;
    let navigate = use_navigate();
    let resume = move || {
        let leavable = move || path.with_untracked(|p| LEAVABLE.contains(&p.as_str()));
        if document().visibility_state() != VisibilityState::Visible || !leavable() {
            return;
        }
        let navigate = navigate.clone();
        spawn_local(async move {
            let Ok(Some(notice)) = api::push_notice().await else {
                return;
            };
            if notice.waiting && !opened(&notice.session_id) && leavable() {
                mark_opened(&notice.session_id);
                navigate(&format!("/write/{}", notice.session_id), Default::default());
            }
        });
    };
    resume();
    let listener = window_event_listener_untyped("visibilitychange", move |_| resume());
    on_cleanup(move || listener.remove());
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
        Mode::Wait => view! { <Message><p class="meta">"Loading…"</p></Message> }.into_any(),
        Mode::Store => view! { <StoreWrite id=id.clone()/> }.into_any(),
        Mode::Link => view! { <LinkWrite id=id.clone() link=link.clone()/> }.into_any(),
        Mode::Missing => {
            let msg = match store.state() {
                SyncState::Offline => {
                    "This session isn't on this device yet, and you're offline. Open it again when you're online."
                }
                SyncState::SignedOut => "Sign in to see this session.",
                _ => "Session not found.",
            };
            view! { <Message><p class="warn">{msg}</p> <p><a href="/app/">"Home"</a></p></Message> }
                .into_any()
        }
    }
}

/// `Friday 18 December 2026`.
fn long_date(local_date: &str) -> String {
    local_date.parse::<jiff::civil::Date>().map_or_else(
        |_| local_date.to_owned(),
        |d| d.strftime("%A %-d %B %Y").to_string(),
    )
}

/// A page that has only a message to show.
#[component]
fn Message(children: Children) -> impl IntoView {
    view! {
        <header class="band"><h1>"Notes"</h1></header>
        <div class="page">{children()}</div>
    }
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
fn StoreWrite(id: String) -> impl IntoView {
    let store = use_store();
    let sid = id.clone();
    let session = Memo::new(move |_| store.get::<SessionRow>(&sid));
    let heading = Memo::new(move |_| {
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
        Some((long_date(&s.local_date), name))
    });
    let (refl, intent) = (
        entry(store, &id, EntryKind::Reflection),
        entry(store, &id, EntryKind::Intention),
    );
    let reflection = RwSignal::new(refl.map(|e| e.body).unwrap_or_default());
    let intention = RwSignal::new(intent.map(|e| e.body).unwrap_or_default());
    // As loaded or last saved; only a change rewrites the session.
    let saved_instructor = StoredValue::new(
        session
            .get_untracked()
            .and_then(|s| s.instructor)
            .unwrap_or_default(),
    );
    let instructor = RwSignal::new(saved_instructor.get_value());
    let status = RwSignal::new(None::<(bool, String)>);

    let save = Callback::new(move |()| {
        let result = [
            (EntryKind::Reflection, reflection.get_untracked()),
            (EntryKind::Intention, intention.get_untracked()),
        ]
        .into_iter()
        .try_for_each(|(kind, text)| {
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
                        kind,
                        body: text.to_owned(),
                        created_at,
                        updated_at: String::new(),
                        deleted: false,
                    })
                }
            }
        })
        .and_then(|()| {
            let text = instructor.get_untracked().trim().to_owned();
            if text == saved_instructor.get_value() {
                return Ok(());
            }
            if let Some(s) = store.get::<SessionRow>(&id) {
                store.put(SessionRow {
                    instructor: (!text.is_empty()).then(|| text.clone()),
                    ..s
                })?;
            }
            saved_instructor.set_value(text);
            Ok(())
        });
        status.set(Some(match result {
            Ok(()) => (true, "Saved.".to_owned()),
            Err(e) => (false, e.to_string()),
        }));
    });

    // Saving the instructor changes the session; don't rebuild the form for that.
    let exists = Memo::new(move |_| session.with(Option::is_some));
    move || match exists.get() {
        false => {
            view! { <Message><p class="warn">"This session was deleted."</p></Message> }.into_any()
        }
        true => {
            let (date, dojo) = heading.get().unwrap_or_default();
            view! {
            <WriteForm
                date
                dojo
                reflection
                intention
                instructor
                status
                on_save=save
            />
            }
            .into_any()
        }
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
    let instructor = RwSignal::new(String::new());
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
                &instructor.get_untracked(),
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
        <Suspense fallback=|| view! { <Message><p class="meta">"Loading…"</p></Message> }>
            {move || page.get().map(|r| match r {
                Ok(p) => {
                    reflection.set(p.reflection.clone());
                    intention.set(p.intention.clone());
                    instructor.set(p.instructor.clone());
                    view! {
                        <WriteForm
                            date=long_date(&p.local_date)
                            dojo=p.dojo.clone()
                            reflection
                            intention
                            instructor
                            status
                            on_save=save
                        />
                    }
                    .into_any()
                }
                Err(WriteError::Network(_)) => view! {
                    <Message><p class="warn">"You're offline. Open this link again when you're online."</p></Message>
                }
                .into_any(),
                Err(WriteError::Denied) => view! {
                    <Message>
                        <p class="warn">"This link has expired or isn't valid. " <a href="/login" rel="external">"Sign in"</a> " to write."</p>
                    </Message>
                }
                .into_any(),
                Err(e) => view! { <Message><p class="warn">{e.to_string()}</p></Message> }.into_any(),
            })}
        </Suspense>
    }
}

#[component]
fn WriteForm(
    date: String,
    dojo: String,
    reflection: RwSignal<String>,
    intention: RwSignal<String>,
    instructor: RwSignal<String>,
    status: RwSignal<Option<(bool, String)>>,
    on_save: Callback<()>,
) -> impl IntoView {
    let submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        on_save.run(());
    };
    view! {
        <header class="band">
            <h1>{date}</h1>
            <p class="meta">{dojo}</p>
        </header>
        <div class="page">
        <form class="write" on:submit=submit>
            <label for="reflection">"Notes"</label>
            <textarea id="reflection" rows="6" bind:value=reflection></textarea>
            <label for="intention">"One thing to work on next time"</label>
            <textarea id="intention" class="small" rows="2" bind:value=intention></textarea>
            <label for="instructor">"Instructor"</label>
            <input id="instructor" type="text" placeholder="optional" bind:value=instructor/>
            <button type="submit">"Save"</button>
        </form>
        {move || status.get().map(|(ok, m)| view! {
            <p class=if ok { "" } else { "warn" }>{m}</p>
            {(ok && !intention.with(|i| i.trim().is_empty())).then(|| view! {
                <p>"Next time: " {intention.get_untracked().trim().to_owned()}</p>
            })}
            {ok.then(|| view! { <p><a href="/app/">"Home"</a></p> })}
        })}
        </div>
    }
}
