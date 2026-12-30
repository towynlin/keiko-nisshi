//! `/app/log`: log practice by hand (DESIGN §5 Manual): date, type, dōjō
//! (pick or create), optional event (pick or create), number of sessions,
//! instructor. Writes go to the store, so this works offline.

use jiff::civil::Date;
use keiko_core::sync::{Change, DojoRow, EventRow, HOME_DOJO_ID, SessionRow};
use keiko_core::{SessionType, Source};
use leptos::prelude::*;
use wasm_bindgen::JsValue;

use crate::components::term::{Term, session_type_key};
use crate::dates;
use crate::store::{Store, use_store};

/// Most sessions one log may create.
const MAX_SESSIONS: u32 = 10;
/// Select value for "create a new one".
const NEW: &str = "new";
/// Event host select value for "the dōjō above".
const SAME: &str = "same";

/// The browser's IANA time zone, if it reports one.
fn browser_tz() -> Option<String> {
    let opts = js_sys::Intl::DateTimeFormat::new(&js_sys::Array::new(), &js_sys::Object::new())
        .resolved_options();
    js_sys::Reflect::get(&opts, &JsValue::from_str("timeZone"))
        .ok()?
        .as_string()
}

fn opt(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

#[component]
pub fn Log() -> impl IntoView {
    let store = use_store();
    let dojos = Memo::new(move |_| {
        let mut ds = store.list::<DojoRow>();
        ds.sort_by(|a, b| {
            (b.id == HOME_DOJO_ID)
                .cmp(&(a.id == HOME_DOJO_ID))
                .then_with(|| a.name.cmp(&b.name))
        });
        if !ds.iter().any(|d| d.id == HOME_DOJO_ID) {
            ds.insert(
                0,
                DojoRow {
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
                },
            );
        }
        ds
    });
    let events = Memo::new(move |_| {
        let mut es = store.list::<EventRow>();
        es.sort_by(|a, b| b.starts_on.cmp(&a.starts_on).then(b.id.cmp(&a.id)));
        es
    });
    let home_tz = Memo::new(move |_| {
        store
            .get::<DojoRow>(HOME_DOJO_ID)
            .map(|d| d.timezone)
            .unwrap_or_default()
    });

    let today = dates::today(&store.list::<DojoRow>()).to_string();
    let date = RwSignal::new(today.clone());
    let kind = RwSignal::new(SessionType::Class);
    let dojo = RwSignal::new(HOME_DOJO_ID.to_owned());
    let dojo_name = RwSignal::new(String::new());
    let dojo_city = RwSignal::new(String::new());
    let dojo_tz = RwSignal::new(browser_tz().unwrap_or_default());
    let event = RwSignal::new(String::new());
    let event_name = RwSignal::new(String::new());
    let event_start = RwSignal::new(today.clone());
    let event_end = RwSignal::new(today);
    let event_host = RwSignal::new(SAME.to_owned());
    let event_instructor = RwSignal::new(String::new());
    let count = RwSignal::new("1".to_owned());
    let instructor = RwSignal::new(String::new());
    let msg = RwSignal::new(None::<(bool, String)>);

    let save = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let fail = |m: String| msg.set(Some((false, m)));
        let day = date.get_untracked();
        if day.parse::<Date>().is_err() {
            return fail("Pick a date.".into());
        }
        let n = match count.get_untracked().trim().parse::<u32>() {
            Ok(n) if (1..=MAX_SESSIONS).contains(&n) => n,
            _ => return fail(format!("Sessions: 1 to {MAX_SESSIONS}.")),
        };
        // Set so rows validate; the store sets it again on write.
        let now = Store::now();
        let mut rows: Vec<Change> = vec![];

        let mut dojo_id = dojo.get_untracked();
        let new_dojo = dojo_id == NEW;
        if new_dojo {
            let Some(name) = opt(&dojo_name.get_untracked()) else {
                return fail("Name the new dōjō.".into());
            };
            let tz = dojo_tz.get_untracked().trim().to_owned();
            if jiff::tz::TimeZone::get(&tz).is_err() {
                return fail(format!(
                    "Time zone {tz:?} isn't an IANA name, e.g. Asia/Tokyo."
                ));
            }
            dojo_id = Store::new_id();
            rows.push(
                DojoRow {
                    id: dojo_id.clone(),
                    name,
                    city: opt(&dojo_city.get_untracked()),
                    timezone: tz,
                    is_home: false,
                    lat: None,
                    lon: None,
                    radius_m: None,
                    updated_at: now.clone(),
                    deleted: false,
                }
                .into(),
            );
        }

        let mut event_id = opt(&event.get_untracked());
        let new_event = event_id.as_deref() == Some(NEW);
        if new_event {
            let Some(name) = opt(&event_name.get_untracked()) else {
                return fail("Name the new event.".into());
            };
            let (start, end) = (event_start.get_untracked(), event_end.get_untracked());
            match (start.parse::<Date>(), end.parse::<Date>()) {
                (Ok(s), Ok(e)) if s <= e => {}
                _ => return fail("Event dates: a start, and an end on or after it.".into()),
            }
            let host = match event_host.get_untracked().as_str() {
                SAME => Some(dojo_id.clone()),
                "" => None,
                h => Some(h.to_owned()),
            };
            let id = Store::new_id();
            rows.push(
                EventRow {
                    id: id.clone(),
                    name,
                    dojo_id: host,
                    instructor: opt(&event_instructor.get_untracked()),
                    starts_on: start,
                    ends_on: end,
                    updated_at: now.clone(),
                    deleted: false,
                }
                .into(),
            );
            event_id = Some(id);
        }

        for _ in 0..n {
            rows.push(
                SessionRow {
                    id: Store::new_id(),
                    dojo_id: dojo_id.clone(),
                    event_id: event_id.clone(),
                    session_type: kind.get_untracked(),
                    instructor: opt(&instructor.get_untracked()),
                    local_date: day.clone(),
                    source: Source::Manual,
                    started_at: None,
                    ended_at: None,
                    updated_at: now.clone(),
                    deleted: false,
                }
                .into(),
            );
        }
        // Check every row before writing any.
        if let Some(e) = rows.iter().find_map(|r| r.validate().err()) {
            return fail(e.to_string());
        }
        for r in rows {
            let res = match r {
                Change::Dojos(r) => store.put(r),
                Change::Events(r) => store.put(r),
                Change::Sessions(r) => store.put(r),
                _ => Ok(()),
            };
            if let Err(e) = res {
                return fail(e.to_string());
            }
        }
        // A second day of the same seminar reuses what was just created.
        if new_dojo {
            dojo.set(dojo_id);
        }
        if new_event {
            event.set(event_id.unwrap_or_default());
        }
        let s = if n == 1 { "" } else { "s" };
        msg.set(Some((true, format!("Logged {n} session{s} on {day}."))));
    };

    view! {
        <header class="band"><h1>"Log practice"</h1></header>
        <div class="page">
        <form class="form" on:submit=save>
            <label>"Date " <input type="date" bind:value=date required/></label>
            <fieldset>
                <legend>"Type"</legend>
                {SessionType::ALL.iter().map(|t| {
                    let t = *t;
                    view! {
                        <label class="inline">
                            <input type="radio" name="type" value=t.as_str()
                                prop:checked=move || kind.get() == t
                                on:change=move |_| kind.set(t)/>
                            " " {t.as_str()} " · " <Term key=session_type_key(t)/>
                        </label>
                    }
                }).collect_view()}
            </fieldset>
            <label>
                "Dōjō "
                <select on:change:target=move |ev| dojo.set(ev.target().value())>
                    {move || dojos.get().into_iter().map(|d| {
                        let sel = d.id.clone();
                        view! { <option value=d.id selected=move || dojo.get() == sel>{d.name}</option> }
                    }).collect_view()}
                    <option value=NEW selected=move || dojo.get() == NEW>"New dōjō…"</option>
                </select>
            </label>
            <Show when=move || dojo.get() == NEW>
                <fieldset>
                    <legend>"New dōjō"</legend>
                    <label>"Name " <input type="text" bind:value=dojo_name/></label>
                    <label>"City " <input type="text" bind:value=dojo_city/></label>
                    <label>
                        "Time zone "
                        <input type="text" bind:value=dojo_tz autocapitalize="off" spellcheck="false"
                            placeholder=move || home_tz.get()/>
                    </label>
                </fieldset>
            </Show>
            <label>
                "Event "
                <select on:change:target=move |ev| {
                    let v = ev.target().value();
                    if !v.is_empty() && kind.get_untracked() == SessionType::Class {
                        kind.set(SessionType::Seminar);
                    }
                    event.set(v);
                }>
                    <option value="" selected=move || event.with(String::is_empty)>"None"</option>
                    {move || events.get().into_iter().map(|e| {
                        let sel = e.id.clone();
                        let label = format!("{} ({})", e.name, e.starts_on);
                        view! { <option value=e.id selected=move || event.get() == sel>{label}</option> }
                    }).collect_view()}
                    <option value=NEW selected=move || event.get() == NEW>"New event…"</option>
                </select>
            </label>
            <Show when=move || event.get() == NEW>
                <fieldset>
                    <legend>"New event"</legend>
                    <label>"Name " <input type="text" bind:value=event_name/></label>
                    <label>"Starts " <input type="date" bind:value=event_start/></label>
                    <label>"Ends " <input type="date" bind:value=event_end/></label>
                    <label>
                        "Host dōjō "
                        <select on:change:target=move |ev| event_host.set(ev.target().value())>
                            <option value=SAME selected=move || event_host.get() == SAME>"The dōjō above"</option>
                            <option value="" selected=move || event_host.with(String::is_empty)>"None"</option>
                            {move || dojos.get().into_iter().map(|d| {
                                let sel = d.id.clone();
                                view! { <option value=d.id selected=move || event_host.get() == sel>{d.name}</option> }
                            }).collect_view()}
                        </select>
                    </label>
                    <label>"Instructor " <input type="text" bind:value=event_instructor/></label>
                </fieldset>
            </Show>
            <label>
                "Sessions "
                <input type="number" min="1" max=MAX_SESSIONS step="1" inputmode="numeric" bind:value=count/>
            </label>
            <label>"Instructor " <input type="text" bind:value=instructor placeholder="optional"/></label>
            <p><button type="submit" disabled=move || !store.ready()>"Log"</button></p>
            {move || msg.get().map(|(ok, m)| view! {
                <p class=if ok { "" } else { "warn" }>{m}</p>
                {ok.then(|| view! { <p><a href="/app/">"Home"</a></p> })}
            })}
        </form>
        </div>
    }
}
