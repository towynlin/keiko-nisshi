//! `/app/backfill`: practice from before the app. (a) A starting offset,
//! `days_before_app` on the current rank; (b) dated sessions with
//! `source = backfill`.

use jiff::civil::Date;
use keiko_core::sync::{DojoRow, HOME_DOJO_ID, RankRow, SessionRow};
use keiko_core::{SessionType, Source, current_rank_row};
use leptos::prelude::*;

use crate::components::term::Term;
use crate::store::{Store, use_store};

/// Most sessions added per date in one go.
const MAX_PER_DATE: u32 = 10;

#[component]
pub fn Backfill() -> impl IntoView {
    view! {
        <h1>"Backfill"</h1>
        <p class="meta">"Practice from before you used the app. " <a href="/app/ranks">"Ranks"</a></p>
        <Offset/>
        <Dated/>
    }
}

#[component]
fn Offset() -> impl IntoView {
    let store = use_store();
    let current = Memo::new(move |_| current_rank_row(&store.list::<RankRow>()).cloned());
    // `None`: show the stored value.
    let draft = RwSignal::new(None::<String>);
    let msg = RwSignal::new(None::<(bool, String)>);
    let value = move || {
        draft
            .get()
            .or_else(|| current.with(|c| c.as_ref().map(|r| r.days_before_app.to_string())))
            .unwrap_or_default()
    };
    let save = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let Some(mut row) = current.get_untracked() else {
            return;
        };
        let text = draft.get_untracked().unwrap_or_default();
        let days = match text.trim().parse::<i64>() {
            Ok(n) if (0..=100_000).contains(&n) => n,
            _ => {
                msg.set(Some((
                    false,
                    "Enter a whole number of days, 0 or more.".into(),
                )));
                return;
            }
        };
        row.days_before_app = days;
        msg.set(Some(match store.put(row) {
            Ok(()) => {
                draft.set(None);
                (true, "Saved.".into())
            }
            Err(e) => (false, e.to_string()),
        }));
    };
    view! {
        <h2>"Starting offset"</h2>
        {move || match current.get() {
            None => view! {
                <p>"Add your current rank first: " <a href="/app/ranks">"Ranks"</a></p>
            }.into_any(),
            Some(r) => view! {
                <p>
                    "Days you practiced between your " <Term key=r.rank.clone()/>
                    " (" {r.awarded_on.clone()} ") and your first day with the app. They are added to the "
                    "count as they are, without a breakdown by type. If you also enter some of those days "
                    "below, leave them out here so they aren't counted twice."
                </p>
            }.into_any(),
        }}
        <form class="form" on:submit=save>
            <label>
                "Days before the app "
                <input
                    type="number"
                    min="0"
                    step="1"
                    inputmode="numeric"
                    prop:value=value
                    on:input:target=move |ev| draft.set(Some(ev.target().value()))
                    disabled=move || current.with(Option::is_none)
                />
            </label>
            <p>
                <button type="submit" disabled=move || current.with(Option::is_none) || draft.with(Option::is_none)>
                    "Save"
                </button>
            </p>
            {move || msg.get().map(|(ok, m)| view! { <p class=if ok { "" } else { "warn" }>{m}</p> })}
        </form>
    }
}

#[component]
fn Dated() -> impl IntoView {
    let store = use_store();
    let dojos = Memo::new(move |_| store.list::<DojoRow>());
    let backfilled = Memo::new(move |_| {
        let mut v: Vec<SessionRow> = store
            .list::<SessionRow>()
            .into_iter()
            .filter(|s| s.source == Source::Backfill)
            .collect();
        v.sort_by(|a, b| b.local_date.cmp(&a.local_date).then(b.id.cmp(&a.id)));
        v
    });

    let pick = RwSignal::new(String::new());
    let dates = RwSignal::new(Vec::<String>::new());
    let kind = RwSignal::new(SessionType::Class);
    let dojo = RwSignal::new(HOME_DOJO_ID.to_owned());
    let count = RwSignal::new("1".to_owned());
    let msg = RwSignal::new(None::<(bool, String)>);

    let add_date = move || {
        let d = pick.get_untracked();
        if d.parse::<Date>().is_err() {
            return;
        }
        dates.update(|v| {
            if !v.contains(&d) {
                v.push(d);
                v.sort();
            }
        });
    };
    let save = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let n = match count.get_untracked().trim().parse::<u32>() {
            Ok(n) if (1..=MAX_PER_DATE).contains(&n) => n,
            _ => {
                msg.set(Some((
                    false,
                    format!("Sessions per date: 1 to {MAX_PER_DATE}."),
                )));
                return;
            }
        };
        let list = dates.get_untracked();
        if list.is_empty() {
            msg.set(Some((false, "Add at least one date.".into())));
            return;
        }
        let mut added = 0;
        for d in &list {
            for _ in 0..n {
                let row = SessionRow {
                    id: Store::new_id(),
                    dojo_id: dojo.get_untracked(),
                    event_id: None,
                    session_type: kind.get_untracked(),
                    instructor: None,
                    local_date: d.clone(),
                    source: Source::Backfill,
                    started_at: None,
                    ended_at: None,
                    updated_at: String::new(),
                    deleted: false,
                };
                if let Err(e) = store.put(row) {
                    msg.set(Some((false, e.to_string())));
                    return;
                }
                added += 1;
            }
        }
        dates.set(Vec::new());
        msg.set(Some((true, format!("Added {added} sessions."))));
    };
    let dojo_name = move |id: &str| {
        dojos.with(|ds| {
            ds.iter()
                .find(|d| d.id == id)
                .map_or_else(|| id.to_owned(), |d| d.name.clone())
        })
    };

    view! {
        <h2>"Dated sessions"</h2>
        <p class="meta">"For days you remember. Each becomes a session marked as backfill."</p>
        <form class="form" on:submit=save>
            <label>
                "Date "
                <input type="date" bind:value=pick/>
                " "
                <button type="button" on:click=move |_| add_date()>"Add date"</button>
            </label>
            <ul class="chips">
                {move || dates.get().into_iter().map(|d| {
                    let rm = d.clone();
                    view! {
                        <li>
                            {d} " "
                            <button type="button" class="link" aria-label="Remove"
                                on:click=move |_| dates.update(|v| v.retain(|x| *x != rm))>"×"</button>
                        </li>
                    }
                }).collect_view()}
            </ul>
            <label>
                "Type "
                <select on:change:target=move |ev| {
                    if let Ok(t) = ev.target().value().parse() {
                        kind.set(t);
                    }
                }>
                    {SessionType::ALL.iter().map(|t| {
                        let t = *t;
                        let key = match t {
                            SessionType::Class => "tsujo-geiko",
                            SessionType::Seminar => "koshukai",
                            SessionType::Visit => "degeiko",
                        };
                        let label = keiko_core::term(key)
                            .map_or_else(|| t.to_string(), |g| format!("{t} · {} {}", g.romaji, g.kanji));
                        view! { <option value=t.as_str() selected=move || kind.get() == t>{label}</option> }
                    }).collect_view()}
                </select>
            </label>
            <label>
                "Dōjō "
                <select on:change:target=move |ev| dojo.set(ev.target().value())>
                    {move || {
                        let mut ds = dojos.get();
                        if !ds.iter().any(|d| d.id == HOME_DOJO_ID) {
                            ds.insert(0, DojoRow {
                                id: HOME_DOJO_ID.into(),
                                name: "Home dōjō".into(),
                                city: None,
                                timezone: String::new(),
                                is_home: true,
                                lat: None,
                                lon: None,
                                radius_m: None,
                                updated_at: String::new(),
                                deleted: false,
                            });
                        }
                        ds.into_iter().map(|d| {
                            let sel = d.id.clone();
                            view! { <option value=d.id selected=move || dojo.get() == sel>{d.name}</option> }
                        }).collect_view()
                    }}
                </select>
            </label>
            <label>
                "Sessions on each date "
                <input type="number" min="1" max=MAX_PER_DATE step="1" inputmode="numeric" bind:value=count/>
            </label>
            <p>
                <button type="submit" disabled=move || !store.ready() || dates.with(Vec::is_empty)>
                    {move || {
                        let n = dates.with(Vec::len) as u32 * count.with(|c| c.trim().parse::<u32>().unwrap_or(0));
                        format!("Add {n} sessions")
                    }}
                </button>
            </p>
            {move || msg.get().map(|(ok, m)| view! { <p class=if ok { "" } else { "warn" }>{m}</p> })}
        </form>
        <h3>"Backfilled"</h3>
        <Show when=move || backfilled.with(Vec::is_empty)>
            <p class="meta">"None yet."</p>
        </Show>
        <ul class="rows">
            {move || backfilled.get().into_iter().map(|s| {
                let id = s.id.clone();
                view! {
                    <li>
                        {s.local_date.clone()} " · " {s.session_type.as_str()} " · " {dojo_name(&s.dojo_id)} " "
                        <button type="button" class="link" on:click=move |_| {
                            _ = store.delete::<SessionRow>(&id);
                        }>"Delete"</button>
                    </li>
                }
            }).collect_view()}
        </ul>
    }
}
