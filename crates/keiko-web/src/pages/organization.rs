//! `/app/settings/organization`: current membership and its history. A change
//! closes the open membership and adds one; ranks are never rewritten (DESIGN §6).

use jiff::civil::Date;
use keiko_core::sync::{DojoRow, HOME_DOJO_ID, MembershipRow};
use keiko_core::{change_membership, current_membership_row};
use leptos::prelude::*;

use crate::dates;
use crate::requirements::use_requirements;
use crate::store::{Store, use_store};

#[component]
pub fn Organization() -> impl IntoView {
    let store = use_store();
    let reqs = use_requirements();
    let today = Memo::new(move |_| dates::today(&store.list::<DojoRow>()));
    let history = Memo::new(move |_| {
        let mut v = store.list::<MembershipRow>();
        v.sort_by(|a, b| b.joined_on.cmp(&a.joined_on).then(b.id.cmp(&a.id)));
        v
    });
    let current =
        Memo::new(move |_| history.with(|h| current_membership_row(h, today.get()).cloned()));
    let name = move |id: &str| reqs.with(|c| c.org_name(id).to_owned());

    let org_id = RwSignal::new(String::new());
    let on = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let done = RwSignal::new(None::<String>);
    Effect::new(move |was: Option<bool>| {
        let ready = store.ready();
        if ready && was != Some(true) {
            on.set(today.get_untracked().to_string());
        }
        ready
    });

    let save = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        done.set(None);
        let org = org_id.get_untracked();
        if org.is_empty() {
            error.set(Some("Pick an organization.".into()));
            return;
        }
        let Ok(date) = on.get_untracked().parse::<Date>() else {
            error.set(Some("Pick a date.".into()));
            return;
        };
        let rows = history.get_untracked();
        let writes = match change_membership(&rows, &org, Some(HOME_DOJO_ID), date, Store::new_id())
        {
            Ok(w) => w,
            Err(e) => {
                error.set(Some(e.to_string()));
                return;
            }
        };
        for w in writes {
            if let Err(e) = store.put(w) {
                error.set(Some(e.to_string()));
                return;
            }
        }
        error.set(None);
        done.set(Some(format!("Member of {} from {date}.", name(&org))));
    };

    view! {
        <header class="band"><h1>"Organization"</h1></header>
        <div class="page">
        <p>
            {move || match current.get() {
                Some(m) => format!("Current: {} since {}.", name(&m.org_id), m.joined_on),
                None => "No current membership. Progress uses the organization that awarded your current rank.".to_owned(),
            }}
        </p>
        <p class="meta">"Its requirements apply to your next rank. Changing it adds a membership and keeps your past ranks as they are."</p>
        <form class="form" on:submit=save>
            <label>
                "Organization "
                <select on:change:target=move |ev| org_id.set(ev.target().value())>
                    <option value="" selected=move || org_id.get().is_empty()>"—"</option>
                    {move || reqs.with(|c| c.orgs.iter().map(|o| {
                        let id = o.id.clone();
                        let sel = id.clone();
                        view! { <option value=id selected=move || org_id.get() == sel>{o.name.clone()}</option> }
                    }).collect_view())}
                </select>
            </label>
            <Show when=move || !reqs.loaded()>
                <p class="meta">"Organizations load once you are online."</p>
            </Show>
            <label>"From " <input type="date" required bind:value=on/></label>
            <p><button type="submit" disabled=move || !store.ready()>"Change organization"</button></p>
            {move || error.get().map(|e| view! { <p class="warn">{e}</p> })}
            {move || done.get().map(|d| view! { <p>{d}</p> })}
        </form>
        <h2>"History"</h2>
        <ul class="rows">
            {move || history.get().into_iter().map(|m| view! {
                <li>
                    {name(&m.org_id)} " · " {m.joined_on.clone()} " – "
                    {m.left_on.clone().unwrap_or_else(|| "now".into())}
                </li>
            }).collect_view()}
        </ul>
        <p class="meta"><a href="/app/ranks">"Ranks"</a></p>
        </div>
    }
}
