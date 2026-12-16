//! `GET /`: rank progress (or the `COUNT_*` day counter without a rank), last intention,
//! recent sessions, and the manual log form.
//! `POST /log`: creates manual sessions at the home dōjō.

use std::collections::HashSet;

use axum::extract::{Form, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use jiff::Timestamp;
use jiff::civil::Date;
use keiko_core::{ByType, CountMode, Progress, SessionType, Source, count_days, local_date};
use maud::html;
use serde::Deserialize;

use crate::app::AppState;
use crate::auth::User;
use crate::ranks;
use crate::store::{self, NewSession, Session, StoredRank};
use crate::web::layout::{Markup, page};
use keiko_core::sync::HOME_DOJO_ID;

/// How many recent sessions the home page lists.
pub const RECENT: i64 = 14;
/// Most sessions one manual log may create.
pub const MAX_LOG_SESSIONS: u8 = 10;
/// Upper bound for `COUNT_OFFSET_DAYS` and `COUNT_TARGET_DAYS`.
pub const MAX_COUNT_DAYS: u32 = 100_000;
/// Earliest date a manual log accepts.
const MIN_LOG_DATE: Date = jiff::civil::date(1900, 1, 1);

/// Day counter settings (`COUNT_SINCE`, `COUNT_OFFSET_DAYS`, `COUNT_TARGET_DAYS`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CountConfig {
    /// First counted day. Unset: the page shows only the raw total.
    pub since: Option<Date>,
    /// Days practiced before the app existed, added to the total.
    pub offset_days: u32,
    pub target_days: Option<u32>,
}

impl CountConfig {
    /// Parse the raw env values. Offset and target need `since`.
    pub fn parse(
        since: Option<&str>,
        offset: Option<&str>,
        target: Option<&str>,
    ) -> Result<Self, String> {
        let since = since
            .map(|s| parse_date(s).ok_or("COUNT_SINCE must be a YYYY-MM-DD date"))
            .transpose()?;
        let days = |name: &str, v: &str, min: u32| {
            v.trim()
                .parse::<u32>()
                .ok()
                .filter(|n| (min..=MAX_COUNT_DAYS).contains(n))
                .ok_or(format!(
                    "{name} must be an integer from {min} to {MAX_COUNT_DAYS}"
                ))
        };
        let offset_days = offset
            .map(|v| days("COUNT_OFFSET_DAYS", v, 0))
            .transpose()?
            .unwrap_or(0);
        let target_days = target
            .map(|v| days("COUNT_TARGET_DAYS", v, 1))
            .transpose()?;
        if since.is_none() && (offset_days != 0 || target_days.is_some()) {
            return Err("COUNT_OFFSET_DAYS and COUNT_TARGET_DAYS need COUNT_SINCE".into());
        }
        Ok(Self {
            since,
            offset_days,
            target_days,
        })
    }
}

/// A strict `YYYY-MM-DD` date.
pub fn parse_date(s: &str) -> Option<Date> {
    let b = s.as_bytes();
    let shape = b.len() == 10
        && b.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        });
    shape.then(|| s.parse().ok()).flatten()
}

/// What the counter shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counter {
    /// Distinct practice days (plus the offset when `since` is set).
    pub days: u32,
    /// Days per type, not including the offset.
    pub by_type: ByType,
    pub offset: u32,
    pub target: Option<u32>,
    pub since: Option<Date>,
}

/// Count distinct days per `cfg`. Without `since`, every session counts and
/// offset and target don't apply.
pub fn counter(cfg: &CountConfig, sessions: Vec<(Date, SessionType)>) -> Counter {
    let c = count_days(sessions, cfg.since.unwrap_or(Date::MIN));
    let offset = if cfg.since.is_some() {
        cfg.offset_days
    } else {
        0
    };
    Counter {
        days: c.days.total.saturating_add(offset),
        by_type: c.days.by_type,
        offset,
        target: cfg.since.and(cfg.target_days),
        since: cfg.since,
    }
}

fn internal_error(e: sqlx::Error) -> Response {
    tracing::error!(error = %e, "home page query failed");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}

fn today(state: &AppState) -> Date {
    local_date(Timestamp::now(), &state.home_tz)
}

pub async fn home(_: User, State(state): State<AppState>) -> Response {
    let loaded = async {
        let days = store::session_days(&state.db).await?;
        let intention = store::latest_intention(&state.db).await?;
        let recent = store::recent_sessions(&state.db, RECENT).await?;
        let reflected = store::reflected_recent(&state.db, RECENT).await?;
        let progress = ranks::current_progress(&state.db, today(&state)).await?;
        Ok::<_, sqlx::Error>((days, intention, recent, reflected, progress))
    }
    .await;
    let (days, intention, recent, reflected, progress) = match loaded {
        Ok(v) => v,
        Err(e) => return internal_error(e),
    };
    let reflected: HashSet<String> = reflected.into_iter().collect();
    let counter_html = match &progress {
        Some((rank, p)) => rank_view(rank, p),
        None => counter_view(&counter(&state.count, days)),
    };
    Html(
        page(
            "keiko-nisshi",
            html! {
                h1 { "keiko-nisshi" }
                (counter_html)
                (intention_view(intention.as_deref()))
                (log_form(today(&state), None))
                (recent_view(&recent, &reflected))
                p { a href="/passkeys" { "Passkeys" } }
                form method="post" action="/logout" { button { "Sign out" } }
            },
        )
        .into_string(),
    )
    .into_response()
}

fn counter_view(c: &Counter) -> Markup {
    let types = types_line(&c.by_type, c.offset);
    html! {
        section {
            @match (c.since, c.target) {
                (Some(_), Some(target)) => h2 { (c.days) " / " (target) " days" },
                (Some(_), None) => h2 { (c.days) " days" },
                (None, _) => h2 { (c.days) " days logged" },
            }
            @if let Some(since) = c.since {
                p { (types) }
                p { "Since " (since.to_string()) }
            }
        }
    }
}

/// Glossary romaji for a rank key, else the key.
fn rank_name(key: &str) -> &str {
    keiko_core::term(key).map_or(key, |t| t.romaji)
}

fn types_line(by_type: &ByType, before_app: u32) -> String {
    SessionType::ALL
        .iter()
        .map(|t| format!("{} {t}", by_type.get(*t)))
        .chain((before_app > 0).then(|| format!("{before_app} before the app")))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Progress from the current rank toward the next.
fn rank_view(rank: &StoredRank, p: &Progress) -> Markup {
    let unit = match p.requirement.as_ref().map(|r| r.count_mode) {
        Some(CountMode::Sessions) => "sessions",
        _ => "days",
    };
    html! {
        section {
            @match p.target_days {
                Some(target) => h2 { (p.count.total) " / " (target) " " (unit) },
                None => h2 { (p.count.total) " " (unit) },
            }
            p { (types_line(&p.count.by_type, rank.rank.days_before_app)) }
            @if let Some(min) = p.min_months {
                p { (p.months_elapsed) " / " (min) " months" }
            }
            p {
                (rank_name(&rank.rank.rank)) " since " (p.start.to_string())
                @if let Some(next) = p.next_rank { " · toward " (rank_name(next)) }
            }
            @match (&p.requirement, p.next_rank) {
                (Some(r), _) => p {
                    "Requirement: " (r.org_id)
                    @if p.inherited { " (inherited, unverified)" }
                    @if let Some(url) = &r.source_url { " · " a href=(url) { "source" } }
                    @if p.satisfied { " · met" }
                },
                (None, Some(_)) => p { "No verified requirement found." },
                (None, None) => {},
            }
        }
    }
}

fn intention_view(intention: Option<&str>) -> Markup {
    html! {
        section {
            h2 { "Intention" }
            @match intention {
                Some(text) => blockquote {
                    @for line in text.lines().filter(|l| !l.trim().is_empty()) {
                        p { strong { (line) } }
                    }
                },
                None => p { "No intention yet." },
            }
        }
    }
}

fn log_form(today: Date, error: Option<&str>) -> Markup {
    let today = today.to_string();
    html! {
        section {
            h2 { "Log practice" }
            @if let Some(error) = error { p role="alert" { (error) } }
            form method="post" action="/log" {
                label { "Date " input type="date" name="date" value=(today) max=(today) required; }
                " "
                label {
                    "Sessions "
                    input type="number" name="count" value="1" min="1"
                        max=(MAX_LOG_SESSIONS) required;
                }
                " "
                button { "Log" }
            }
        }
    }
}

fn recent_view(recent: &[Session], reflected: &HashSet<String>) -> Markup {
    html! {
        section {
            h2 { "Recent sessions" }
            @if recent.is_empty() {
                p { "None yet." }
            } @else {
                table {
                    thead { tr { th { "Date" } th { "Source" } th { "Reflection" } } }
                    tbody {
                        @for s in recent {
                            tr {
                                td { a href={ "/write/" (s.id) } { (s.local_date.to_string()) } }
                                td { (s.source.as_str()) }
                                td { @if reflected.contains(&s.id) { "yes" } @else { "—" } }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Deserialize)]
pub struct LogForm {
    date: String,
    count: String,
}

/// Validate a manual log: a date from 1900 through `today`, and 1 to `MAX_LOG_SESSIONS`.
pub fn parse_log(date: &str, count: &str, today: Date) -> Result<(Date, u8), &'static str> {
    let date = parse_date(date.trim()).ok_or("Date must be YYYY-MM-DD.")?;
    if date > today {
        return Err("Date can't be in the future.");
    }
    if date < MIN_LOG_DATE {
        return Err("Date is too early.");
    }
    let count = count
        .trim()
        .parse::<u8>()
        .ok()
        .filter(|n| (1..=MAX_LOG_SESSIONS).contains(n))
        .ok_or("Sessions must be 1 to 10.")?;
    Ok((date, count))
}

pub async fn log(_: User, State(state): State<AppState>, Form(form): Form<LogForm>) -> Response {
    let today = today(&state);
    let (local_date, count) = match parse_log(&form.date, &form.count, today) {
        Ok(v) => v,
        Err(msg) => {
            let body = page(
                "Log practice",
                html! { (log_form(today, Some(msg))) p { a href="/" { "Home" } } },
            );
            return (StatusCode::BAD_REQUEST, Html(body.into_string())).into_response();
        }
    };
    let new = NewSession {
        dojo_id: HOME_DOJO_ID,
        session_type: SessionType::Class,
        local_date,
        source: Source::Manual,
        started_at: None,
        ended_at: None,
    };
    let result = async {
        let mut tx = state.db.begin().await?;
        for _ in 0..count {
            store::insert_session(&mut *tx, &new).await?;
        }
        tx.commit().await
    }
    .await;
    if let Err(e) = result {
        return internal_error(e);
    }
    tracing::info!(%local_date, count, "manual log");
    Redirect::to("/").into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use SessionType::*;
    use jiff::civil::date;

    #[test]
    fn config_parses_and_validates() {
        assert_eq!(
            CountConfig::parse(None, None, None),
            Ok(CountConfig::default())
        );
        let c = CountConfig::parse(Some("2025-01-31"), Some("50"), Some("300")).unwrap();
        assert_eq!(
            c,
            CountConfig {
                since: Some(date(2025, 1, 31)),
                offset_days: 50,
                target_days: Some(300)
            }
        );
        for bad in [
            "2025-1-31",
            "2025-02-30",
            "2025-01-31T00:00",
            "x",
            " 2025-01-31",
        ] {
            assert!(CountConfig::parse(Some(bad), None, None).is_err(), "{bad}");
        }
        let since = Some("2025-01-31");
        for bad in ["-1", "x", "100001", "1.5"] {
            assert!(CountConfig::parse(since, Some(bad), None).is_err(), "{bad}");
            assert!(CountConfig::parse(since, None, Some(bad)).is_err(), "{bad}");
        }
        assert!(CountConfig::parse(since, None, Some("0")).is_err());
        assert!(CountConfig::parse(None, Some("5"), None).is_err());
        assert!(CountConfig::parse(None, None, Some("300")).is_err());
    }

    #[test]
    fn counter_counts_distinct_days_with_since_offset_and_target() {
        let rows = vec![
            (date(2025, 1, 30), Class),
            (date(2025, 2, 1), Class),
            (date(2025, 2, 1), Class),
            (date(2025, 2, 2), Seminar),
        ];
        let cfg = CountConfig {
            since: Some(date(2025, 1, 31)),
            offset_days: 10,
            target_days: Some(300),
        };
        let c = counter(&cfg, rows.clone());
        assert_eq!(c.days, 12);
        assert_eq!((c.by_type.class, c.by_type.seminar), (1, 1));
        assert_eq!(c.target, Some(300));

        let raw = counter(&CountConfig::default(), rows);
        assert_eq!((raw.days, raw.offset, raw.target), (3, 0, None));
    }

    #[test]
    fn log_input_is_bounded() {
        let today = date(2026, 12, 15);
        assert_eq!(parse_log("2026-12-15", "1", today), Ok((today, 1)));
        assert_eq!(
            parse_log("2026-01-01", "10", today),
            Ok((date(2026, 1, 1), 10))
        );
        for (d, n) in [
            ("2026-12-16", "1"),
            ("1899-12-31", "1"),
            ("2026-13-01", "1"),
            ("", "1"),
            ("2026-12-15", "0"),
            ("2026-12-15", "11"),
            ("2026-12-15", "-1"),
            ("2026-12-15", "300"),
            ("2026-12-15", ""),
        ] {
            assert!(parse_log(d, n, today).is_err(), "{d} {n}");
        }
    }
}
