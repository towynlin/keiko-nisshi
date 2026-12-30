//! `/app/ranks`: progress, rank history, add/edit/delete.

use keiko_core::sync::{DojoRow, MembershipRow, RankRow};
use keiko_core::{RANKS, current_membership_row, next_rank, rank_label};
use leptos::prelude::*;

use crate::components::progress::ProgressCard;
use crate::components::term::Term;
use crate::dates;
use crate::requirements::use_requirements;
use crate::store::{Store, use_store};

fn opt(s: String) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_owned())
}

#[component]
pub fn Ranks() -> impl IntoView {
    let store = use_store();
    let reqs = use_requirements();
    let history = Memo::new(move |_| {
        let mut v = store.list::<RankRow>();
        v.sort_by(|a, b| b.awarded_on.cmp(&a.awarded_on).then(b.id.cmp(&a.id)));
        v
    });

    // Form state. `editing` is the row being edited, `None` to add.
    let editing = RwSignal::new(None::<RankRow>);
    let rank = RwSignal::new(String::new());
    let awarded_on = RwSignal::new(String::new());
    let org_id = RwSignal::new(String::new());
    let registered_on = RwSignal::new(String::new());
    let notes = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);

    let reset = move || {
        untrack(|| {
            editing.set(None);
            let latest = history.with(|h| h.first().map(|r| r.rank.clone()));
            let next = latest.as_deref().and_then(next_rank).unwrap_or("shodan");
            rank.set(next.to_owned());
            let today = dates::today(&store.list::<DojoRow>());
            awarded_on.set(today.to_string());
            let members = store.list::<MembershipRow>();
            org_id.set(
                current_membership_row(&members, today)
                    .map(|m| m.org_id.clone())
                    .unwrap_or_default(),
            );
            registered_on.set(String::new());
            notes.set(String::new());
            error.set(None);
        });
    };
    // Defaults come from the replica, so set them once it has loaded.
    Effect::new(move |was: Option<bool>| {
        let ready = store.ready();
        if ready && was != Some(true) {
            reset();
        }
        ready
    });

    let edit = move |r: RankRow| {
        rank.set(r.rank.clone());
        awarded_on.set(r.awarded_on.clone());
        org_id.set(r.org_id.clone().unwrap_or_default());
        registered_on.set(r.registered_on.clone().unwrap_or_default());
        notes.set(r.notes.clone().unwrap_or_default());
        error.set(None);
        editing.set(Some(r));
    };

    let save = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        // The stored row, not the form's copy: backfill may have changed it.
        let base = editing
            .get_untracked()
            .and_then(|r| untrack(|| store.get::<RankRow>(&r.id)));
        let row = RankRow {
            id: base.as_ref().map_or_else(Store::new_id, |r| r.id.clone()),
            rank: rank.get_untracked(),
            awarded_on: awarded_on.get_untracked(),
            org_id: opt(org_id.get_untracked()),
            registered_on: opt(registered_on.get_untracked()),
            notes: opt(notes.get_untracked()),
            days_before_app: base.map_or(0, |r| r.days_before_app),
            updated_at: String::new(),
            deleted: false,
        };
        match store.put(row) {
            Ok(()) => reset(),
            Err(e) => error.set(Some(e.to_string())),
        }
    };

    let delete = move |r: RankRow| {
        let ok = window()
            .confirm_with_message(&format!(
                "Delete {} ({})?",
                rank_label(&r.rank),
                r.awarded_on
            ))
            .unwrap_or(false);
        if ok && let Err(e) = store.delete::<RankRow>(&r.id) {
            error.set(Some(e.to_string()));
        }
    };

    let org_options = move || {
        reqs.with(|c| {
            c.orgs
                .iter()
                .map(|o| {
                    let id = o.id.clone();
                    let sel = id.clone();
                    view! {
                        <option value=id selected=move || org_id.get() == sel>{o.name.clone()}</option>
                    }
                })
                .collect_view()
        })
    };

    view! {
        <header class="band">
            <h1>"Ranks"</h1>
            <ProgressCard/>
        </header>
        <div class="page">
        <p class="meta">
            <a href="/app/backfill">"Backfill"</a> " · "
            <a href="/app/settings/organization">"Organization"</a>
        </p>
        <h2>"History"</h2>
        <Show when=move || store.ready() && history.with(Vec::is_empty)>
            <p class="meta">"No ranks yet."</p>
        </Show>
        <ul class="rows">
            {move || history.get().into_iter().map(|r| {
                let org = r.org_id.as_deref().map(|o| reqs.with(|c| c.org_name(o).to_owned()));
                let (e, d) = (r.clone(), r.clone());
                view! {
                    <li>
                        <strong><Term key=r.rank.clone()/></strong>
                        " · " {r.awarded_on.clone()}
                        {r.registered_on.clone().map(|d| format!(" · registered {d}"))}
                        {org.map(|o| format!(" · {o}"))}
                        {r.notes.clone().map(|n| view! { <br/><span class="meta">{n}</span> })}
                        <br/>
                        <button type="button" class="link" on:click=move |_| edit(e.clone())>"Edit"</button>
                        " "
                        <button type="button" class="link" on:click=move |_| delete(d.clone())>"Delete"</button>
                    </li>
                }
            }).collect_view()}
        </ul>
        <h2>{move || if editing.with(Option::is_some) { "Edit rank" } else { "Add a rank" }}</h2>
        <form class="form" on:submit=save>
            <label>
                "Rank "
                <select on:change:target=move |ev| rank.set(ev.target().value())>
                    {RANKS.iter().map(|k| view! {
                        <option value=*k selected=move || rank.get() == *k>{rank_label(k)}</option>
                    }).collect_view()}
                </select>
            </label>
            <label>"Awarded on " <input type="date" required bind:value=awarded_on/></label>
            <label>
                "Awarded by "
                <select on:change:target=move |ev| org_id.set(ev.target().value())>
                    <option value="" selected=move || org_id.get().is_empty()>"—"</option>
                    {org_options}
                </select>
            </label>
            <Show when=move || !reqs.loaded()>
                <p class="meta">"Organizations load once you are online."</p>
            </Show>
            <label>"Registered on (if different) " <input type="date" bind:value=registered_on/></label>
            <label>"Notes " <input type="text" bind:value=notes/></label>
            <p>
                <button type="submit" disabled=move || !store.ready()>
                    {move || if editing.with(Option::is_some) { "Save" } else { "Add" }}
                </button>
                <Show when=move || editing.with(Option::is_some)>
                    " " <button type="button" class="link" on:click=move |_| reset()>"Cancel"</button>
                </Show>
            </p>
            {move || error.get().map(|e| view! { <p class="warn">{e}</p> })}
        </form>
        </div>
    }
}
