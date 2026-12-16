//! Rank progress (DESIGN §6).

use jiff::ToSpan;
use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use crate::{CountMode, CountsFrom, RequirementStatus, SessionType, Tally, count_days};

/// The kyū/dan ladder, lowest first, as ASCII glossary keys.
pub const RANKS: &[&str] = &[
    "gokyu", "yonkyu", "sankyu", "nikyu", "ikkyu", "shodan", "nidan", "sandan", "yondan", "godan",
    "rokudan", "nanadan", "hachidan",
];

/// The rank after `rank`, or `None` if it is the last or not on the ladder.
pub fn next_rank(rank: &str) -> Option<&'static str> {
    let i = RANKS.iter().position(|r| *r == rank)?;
    RANKS.get(i + 1).copied()
}

/// A `ranks` row, plus practice days logged before the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rank {
    /// Glossary key, e.g. `nidan`.
    pub rank: String,
    pub awarded_on: Date,
    pub registered_on: Option<Date>,
    /// Who awarded it.
    pub org_id: Option<String>,
    /// Added to the count: practice before the app since this rank.
    pub days_before_app: u32,
}

/// An `organizations` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Org {
    pub id: String,
    pub parent_id: Option<String>,
}

/// A `memberships` row. Current on `d` when `joined_on <= d` and `left_on` is
/// absent or after `d`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Membership {
    pub org_id: String,
    pub joined_on: Date,
    pub left_on: Option<Date>,
}

impl Membership {
    /// `joined_on <= d` and `left_on` absent or after `d`.
    pub fn is_current(&self, d: Date) -> bool {
        self.joined_on <= d && self.left_on.is_none_or(|l| l > d)
    }
}

/// The membership current on `today` with the latest `joined_on`.
pub fn current_membership(memberships: &[Membership], today: Date) -> Option<&Membership> {
    memberships
        .iter()
        .filter(|m| m.is_current(today))
        .max_by_key(|m| m.joined_on)
}

/// The current rank among `(id, rank)` pairs: the latest `awarded_on`, then
/// the highest on the ladder, then the largest id.
pub fn current_rank<'a, I>(ranks: I) -> Option<(&'a str, &'a Rank)>
where
    I: IntoIterator<Item = (&'a str, &'a Rank)>,
{
    ranks
        .into_iter()
        .max_by_key(|(id, r)| (r.awarded_on, RANKS.iter().position(|x| *x == r.rank), *id))
}

/// A `rank_requirements` row. Serde matches `GET /api/requirements`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Requirement {
    pub org_id: String,
    /// The rank being worked toward.
    pub rank: String,
    pub min_days: Option<u32>,
    pub min_months: Option<u32>,
    pub count_mode: CountMode,
    pub counts_from: CountsFrom,
    pub status: RequirementStatus,
    pub source_url: Option<String>,
}

/// Progress toward the next rank.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    pub next_rank: Option<&'static str>,
    /// The org whose rules apply: current membership, else the awarding org.
    pub org_id: Option<String>,
    /// The requirement used; its `org_id` is where it came from.
    pub requirement: Option<Requirement>,
    /// True when `requirement` came from an ancestor of `org_id`.
    pub inherited: bool,
    /// Counting starts on this date (inclusive).
    pub start: Date,
    /// In the requirement's mode (`days` if none). `total` includes
    /// `days_before_app`; `by_type` covers logged sessions only.
    pub count: Tally,
    pub target_days: Option<u32>,
    /// Whole calendar months from `start` to `today`.
    pub months_elapsed: u32,
    pub min_months: Option<u32>,
    /// `start + min_months`, clamped to month end (Jan 31 + 1 month = Feb 28).
    pub months_met_on: Option<Date>,
    /// Requirement found and both minimums met.
    pub satisfied: bool,
}

/// Progress from `current` toward the next rank. `sessions` items are
/// (`local_date`, `type`).
pub fn rank_progress<I>(
    current: &Rank,
    orgs: &[Org],
    memberships: &[Membership],
    requirements: &[Requirement],
    sessions: I,
    today: Date,
) -> Progress
where
    I: IntoIterator<Item = (Date, SessionType)>,
{
    let next = next_rank(&current.rank);
    let org_id = current_membership(memberships, today)
        .map(|m| m.org_id.clone())
        .or_else(|| current.org_id.clone());
    let requirement = match (next, &org_id) {
        (Some(r), Some(o)) => resolve(o, r, orgs, requirements),
        _ => None,
    };
    let inherited = matches!((&requirement, &org_id), (Some(r), Some(o)) if r.org_id != *o);

    let start = match requirement.as_ref().map(|r| r.counts_from) {
        Some(CountsFrom::Registered) => current.registered_on.unwrap_or(current.awarded_on),
        _ => current.awarded_on,
    };
    let counted = count_days(sessions, start);
    let mut count = match requirement.as_ref().map(|r| r.count_mode) {
        Some(CountMode::Sessions) => counted.sessions,
        _ => counted.days,
    };
    count.total += current.days_before_app;

    let target_days = requirement.as_ref().and_then(|r| r.min_days);
    let min_months = requirement.as_ref().and_then(|r| r.min_months);
    let months_met_on = min_months.map(|m| add_months(start, m));
    let satisfied = requirement.is_some()
        && target_days.is_none_or(|t| count.total >= t)
        && months_met_on.is_none_or(|d| today >= d);

    Progress {
        next_rank: next,
        org_id,
        requirement,
        inherited,
        start,
        count,
        target_days,
        months_elapsed: months_between(start, today),
        min_months,
        months_met_on,
        satisfied,
    }
}

/// First verified requirement for `rank` at `org` or its nearest ancestor.
fn resolve(org: &str, rank: &str, orgs: &[Org], reqs: &[Requirement]) -> Option<Requirement> {
    let mut id = org;
    // Bounded walk: a cycle in `parent_id` stops after visiting every org.
    for _ in 0..=orgs.len() {
        if let Some(r) = reqs
            .iter()
            .find(|r| r.org_id == id && r.rank == rank && r.status == RequirementStatus::Verified)
        {
            return Some(r.clone());
        }
        id = orgs.iter().find(|o| o.id == id)?.parent_id.as_deref()?;
    }
    None
}

fn add_months(d: Date, m: u32) -> Date {
    d.checked_add(i64::from(m).months()).unwrap_or(Date::MAX)
}

fn months_between(start: Date, today: Date) -> u32 {
    if today <= start {
        return 0;
    }
    let raw = (i32::from(today.year()) - i32::from(start.year())) * 12 + i32::from(today.month())
        - i32::from(start.month());
    let mut m = u32::try_from(raw).unwrap_or(0);
    while m > 0 && add_months(start, m) > today {
        m -= 1;
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use SessionType::*;
    use jiff::civil::date;

    fn s(x: &str) -> String {
        x.to_owned()
    }

    fn nidan(awarded_on: Date) -> Rank {
        Rank {
            rank: s("nidan"),
            awarded_on,
            registered_on: None,
            org_id: None,
            days_before_app: 0,
        }
    }

    fn req(org: &str, status: RequirementStatus) -> Requirement {
        Requirement {
            org_id: s(org),
            rank: s("sandan"),
            min_days: Some(300),
            min_months: Some(24),
            count_mode: CountMode::Days,
            counts_from: CountsFrom::Awarded,
            status,
            source_url: None,
        }
    }

    fn member(org: &str, joined_on: Date, left_on: Option<Date>) -> Membership {
        Membership {
            org_id: s(org),
            joined_on,
            left_on,
        }
    }

    fn orgs() -> Vec<Org> {
        vec![
            Org {
                id: s("hombu"),
                parent_id: None,
            },
            Org {
                id: s("shimboku"),
                parent_id: Some(s("hombu")),
            },
        ]
    }

    const T0: Date = date(2024, 1, 1);
    const TODAY: Date = date(2026, 6, 1);

    fn seminar_day() -> Vec<(Date, SessionType)> {
        let d = date(2025, 3, 7);
        vec![
            (date(2025, 3, 5), Class),
            (d, Seminar),
            (d, Seminar),
            (d, Seminar),
        ]
    }

    #[test]
    fn ladder() {
        assert_eq!(next_rank("gokyu"), Some("yonkyu"));
        assert_eq!(next_rank("ikkyu"), Some("shodan"));
        assert_eq!(next_rank("nidan"), Some("sandan"));
        assert_eq!(next_rank("hachidan"), None);
        assert_eq!(next_rank("bogus"), None);
    }

    #[test]
    fn days_vs_sessions_mode() {
        let m = [member("hombu", T0, None)];
        let mut r = req("hombu", RequirementStatus::Verified);
        let p = rank_progress(&nidan(T0), &orgs(), &m, &[r.clone()], seminar_day(), TODAY);
        assert_eq!(p.count.total, 2);
        assert_eq!(p.count.by_type.seminar, 1);
        r.count_mode = CountMode::Sessions;
        let p = rank_progress(&nidan(T0), &orgs(), &m, &[r], seminar_day(), TODAY);
        assert_eq!(p.count.total, 4);
        assert_eq!(p.count.by_type.seminar, 3);
        assert_eq!(p.target_days, Some(300));
        assert!(!p.satisfied);
    }

    #[test]
    fn inherits_from_parent() {
        let m = [member("shimboku", T0, None)];
        let reqs = [
            req("hombu", RequirementStatus::Verified),
            req("shimboku", RequirementStatus::Inherited),
        ];
        let p = rank_progress(&nidan(T0), &orgs(), &m, &reqs, [], TODAY);
        assert_eq!(p.org_id.as_deref(), Some("shimboku"));
        assert_eq!(p.requirement.unwrap().org_id, "hombu");
        assert!(p.inherited);
    }

    #[test]
    fn own_verified_not_inherited() {
        let m = [member("shimboku", T0, None)];
        let mut own = req("shimboku", RequirementStatus::Verified);
        own.min_days = Some(500);
        let reqs = [req("hombu", RequirementStatus::Verified), own];
        let p = rank_progress(&nidan(T0), &orgs(), &m, &reqs, [], TODAY);
        assert_eq!(p.target_days, Some(500));
        assert!(!p.inherited);
    }

    #[test]
    fn proposed_ignored() {
        let m = [member("hombu", T0, None)];
        let reqs = [req("hombu", RequirementStatus::Proposed)];
        let p = rank_progress(&nidan(T0), &orgs(), &m, &reqs, seminar_day(), TODAY);
        assert_eq!(p.requirement, None);
        assert_eq!(p.target_days, None);
        assert_eq!(p.count.total, 2);
        assert!(!p.satisfied);
    }

    #[test]
    fn counts_from_registration() {
        let m = [member("hombu", T0, None)];
        let mut r = req("hombu", RequirementStatus::Verified);
        r.counts_from = CountsFrom::Registered;
        let mut rank = nidan(T0);
        rank.registered_on = Some(date(2025, 3, 6));
        let p = rank_progress(&rank, &orgs(), &m, &[r.clone()], seminar_day(), TODAY);
        assert_eq!(p.start, date(2025, 3, 6));
        assert_eq!(p.count.total, 1);
        // Falls back to awarded_on when not registered.
        let p = rank_progress(&nidan(T0), &orgs(), &m, &[r], seminar_day(), TODAY);
        assert_eq!(p.start, T0);
        assert_eq!(p.count.total, 2);
    }

    #[test]
    fn org_change_uses_current_membership() {
        let switched = date(2025, 1, 1);
        let m = [
            member("hombu", T0, Some(switched)),
            member("shimboku", switched, None),
        ];
        let mut own = req("shimboku", RequirementStatus::Verified);
        own.min_days = Some(500);
        let reqs = [req("hombu", RequirementStatus::Verified), own];
        let p = rank_progress(&nidan(T0), &orgs(), &m, &reqs, [], TODAY);
        assert_eq!(p.org_id.as_deref(), Some("shimboku"));
        assert_eq!(p.target_days, Some(500));
        let p = rank_progress(&nidan(T0), &orgs(), &m, &reqs, [], date(2024, 6, 1));
        assert_eq!(p.org_id.as_deref(), Some("hombu"));
        assert_eq!(p.target_days, Some(300));
    }

    #[test]
    fn months_boundary() {
        let start = date(2025, 1, 31);
        let m = [member("hombu", start, None)];
        let mut r = req("hombu", RequirementStatus::Verified);
        r.min_days = None;
        r.min_months = Some(1);
        let at = |today| rank_progress(&nidan(start), &orgs(), &m, &[r.clone()], [], today);
        let p = at(date(2025, 2, 27));
        assert_eq!(p.months_met_on, Some(date(2025, 2, 28)));
        assert_eq!(p.months_elapsed, 0);
        assert!(!p.satisfied);
        let p = at(date(2025, 2, 28));
        assert_eq!(p.months_elapsed, 1);
        assert!(p.satisfied);
        assert_eq!(at(date(2025, 3, 30)).months_elapsed, 1);
        assert_eq!(at(date(2025, 3, 31)).months_elapsed, 2);
        assert_eq!(at(date(2024, 12, 1)).months_elapsed, 0);
    }

    #[test]
    fn offset_added() {
        let m = [member("hombu", T0, None)];
        let mut r = req("hombu", RequirementStatus::Verified);
        r.min_days = Some(300);
        let mut rank = nidan(T0);
        rank.days_before_app = 298;
        let p = rank_progress(&rank, &orgs(), &m, &[r], seminar_day(), TODAY);
        assert_eq!(p.count.total, 300);
        assert_eq!(p.count.by_type.class, 1);
        assert!(p.satisfied);
    }

    #[test]
    fn no_membership_falls_back_to_awarding_org() {
        let mut rank = nidan(T0);
        rank.org_id = Some(s("hombu"));
        let reqs = [req("hombu", RequirementStatus::Verified)];
        let p = rank_progress(&rank, &orgs(), &[], &reqs, [], TODAY);
        assert_eq!(p.org_id.as_deref(), Some("hombu"));
        assert!(p.requirement.is_some());
    }

    #[test]
    fn parent_cycle_terminates() {
        let cyc = [
            Org {
                id: s("a"),
                parent_id: Some(s("b")),
            },
            Org {
                id: s("b"),
                parent_id: Some(s("a")),
            },
        ];
        let m = [member("a", T0, None)];
        let p = rank_progress(&nidan(T0), &cyc, &m, &[], [], TODAY);
        assert_eq!(p.requirement, None);
    }
}
