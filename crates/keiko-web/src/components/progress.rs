//! `<ProgressCard/>`: progress from the current rank toward the next, computed
//! on the device from the store and the cached requirements (DESIGN §6).

use keiko_core::sync::{DojoRow, MembershipRow, RankRow, SessionRow};
use keiko_core::{CountMode, Progress, SessionType, progress_from_rows};
use leptos::prelude::*;

use crate::components::stitches::Stitches;
use crate::components::term::Term;
use crate::dates;
use crate::requirements::use_requirements;
use crate::store::use_store;

/// The current rank row and its progress, recomputed when the replica or the
/// requirements change. `None` without a rank.
pub fn use_progress() -> Memo<Option<(RankRow, Progress)>> {
    let store = use_store();
    let reqs = use_requirements();
    Memo::new(move |_| {
        let ranks = store.list::<RankRow>();
        let members = store.list::<MembershipRow>();
        let sessions = store.list::<SessionRow>();
        let today = dates::today(&store.list::<DojoRow>());
        reqs.with(|c| {
            progress_from_rows(&ranks, &members, &sessions, c, today).map(|(r, p)| (r.clone(), p))
        })
    })
}

fn types_line(p: &Progress, before_app: i64) -> String {
    SessionType::ALL
        .iter()
        .map(|t| format!("{} {t}", p.count.by_type.get(*t)))
        .chain((before_app > 0).then(|| format!("{before_app} before the app")))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// No props: reads the store and requirements from context. Links to
/// `/app/ranks` when there is no rank yet.
#[component]
pub fn ProgressCard() -> impl IntoView {
    let store = use_store();
    let reqs = use_requirements();
    let progress = use_progress();
    move || {
        if !store.ready() {
            return view! { <section class="progress"><p class="meta">"Loading…"</p></section> }
                .into_any();
        }
        let Some((rank, p)) = progress.get() else {
            return view! {
                <section class="progress">
                    <p>"No rank yet. " <a href="/app/ranks">"Add your rank"</a> " to see progress."</p>
                </section>
            }
            .into_any();
        };
        let unit = match p.requirement.as_ref().map(|r| r.count_mode) {
            Some(CountMode::Sessions) => "sessions",
            _ => "days",
        };
        let rest = match p.target_days {
            Some(t) => format!(" / {t} {unit}"),
            None => format!(" {unit}"),
        };
        let months = p.min_months.map(|m| {
            let met = p
                .months_met_on
                .map(|d| format!(" · due {d}"))
                .unwrap_or_default();
            format!("{} / {m} months{met}", p.months_elapsed)
        });
        let requirement = match (&p.requirement, p.next_rank) {
            (Some(r), _) => {
                let name = reqs.with(|c| c.org_name(&r.org_id).to_owned());
                let source = r.source_url.clone().map(|u| {
                    view! { " · " <a href=u rel="external noopener" target="_blank">"source"</a> }
                });
                view! {
                    <p class="meta">
                        "Requirement: " {name}
                        {p.inherited.then_some(" (inherited, unverified)")}
                        {source}
                        {p.satisfied.then_some(" · met")}
                    </p>
                }
                .into_any()
            }
            (None, Some(_)) if !reqs.loaded() => {
                view! { <p class="meta">"Requirements not loaded yet: connect once to fetch them."</p> }
                    .into_any()
            }
            (None, Some(_)) => {
                let org = p
                    .org_id
                    .as_deref()
                    .map(|o| reqs.with(|c| c.org_name(o).to_owned()))
                    .unwrap_or_else(|| "no organization".into());
                view! {
                    <p class="meta">
                        "No verified requirement found for " {org} ". "
                        <a href="/app/settings/organization">"Organization"</a>
                    </p>
                }
                .into_any()
            }
            (None, None) => ().into_any(),
        };
        let next = p.next_rank.map(|n| view! { ", toward " <Term key=n/> });
        view! {
            <section class="progress">
                <Stitches done=p.count.total target=p.target_days unit/>
                <h2><strong>{p.count.total}</strong>{rest}</h2>
                <p>{types_line(&p, rank.days_before_app)}</p>
                {months.map(|m| view! { <p>{m}</p> })}
                <p><Term key=rank.rank.clone()/> " since " {p.start.to_string()} {next}</p>
                {requirement}
            </section>
        }
        .into_any()
    }
}
