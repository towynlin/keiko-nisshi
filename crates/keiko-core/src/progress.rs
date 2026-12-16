//! Rank progress from synced rows, as the PWA keeps them, plus the
//! `GET /api/requirements` catalog. Matches the server's `/api/progress`.

use core::fmt;

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::sync::{DojoRow, HOME_DOJO_ID, MembershipRow, RankRow, SessionRow, parse_date};
use crate::{
    Membership, Org, ParseError, Progress, Rank, Requirement, SessionType, current_rank,
    local_date, rank_progress,
};

/// An organization in the catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogOrg {
    pub id: String,
    pub name: String,
    pub url: Option<String>,
    pub parent_id: Option<String>,
}

/// `GET /api/requirements` body (minus `ok`; `other` is dropped). Seed data,
/// read-only to the client.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalog {
    pub orgs: Vec<CatalogOrg>,
    pub requirements: Vec<Requirement>,
}

impl Catalog {
    pub fn org(&self, id: &str) -> Option<&CatalogOrg> {
        self.orgs.iter().find(|o| o.id == id)
    }

    /// The org's name, else its ID.
    pub fn org_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.org(id).map_or(id, |o| o.name.as_str())
    }

    fn core_orgs(&self) -> Vec<Org> {
        self.orgs
            .iter()
            .map(|o| Org {
                id: o.id.clone(),
                parent_id: o.parent_id.clone(),
            })
            .collect()
    }
}

fn date(kind: &'static str, s: &str) -> Result<Date, ParseError> {
    parse_date(s).ok_or_else(|| ParseError {
        kind,
        value: s.to_owned(),
    })
}

impl TryFrom<&RankRow> for Rank {
    type Error = ParseError;
    fn try_from(r: &RankRow) -> Result<Rank, ParseError> {
        Ok(Rank {
            rank: r.rank.clone(),
            awarded_on: date("awarded_on", &r.awarded_on)?,
            registered_on: r
                .registered_on
                .as_deref()
                .map(|d| date("registered_on", d))
                .transpose()?,
            org_id: r.org_id.clone(),
            days_before_app: u32::try_from(r.days_before_app).map_err(|_| ParseError {
                kind: "days_before_app",
                value: r.days_before_app.to_string(),
            })?,
        })
    }
}

impl TryFrom<&MembershipRow> for Membership {
    type Error = ParseError;
    fn try_from(m: &MembershipRow) -> Result<Membership, ParseError> {
        Ok(Membership {
            org_id: m.org_id.clone(),
            joined_on: date("joined_on", &m.joined_on)?,
            left_on: m
                .left_on
                .as_deref()
                .map(|d| date("left_on", d))
                .transpose()?,
        })
    }
}

/// `(local_date, type)` of a live session, as `rank_progress` takes it.
pub fn session_day(s: &SessionRow) -> Option<(Date, SessionType)> {
    (!s.deleted)
        .then(|| parse_date(&s.local_date))
        .flatten()
        .map(|d| (d, s.session_type))
}

/// The current rank row (see [`current_rank`]). Skips tombstones and rows
/// that don't parse.
pub fn current_rank_row(rows: &[RankRow]) -> Option<&RankRow> {
    let ranks: Vec<(&RankRow, Rank)> = rows
        .iter()
        .filter(|r| !r.deleted)
        .filter_map(|r| Some((r, Rank::try_from(r).ok()?)))
        .collect();
    let (id, _) = current_rank(ranks.iter().map(|(r, k)| (r.id.as_str(), k)))?;
    rows.iter().find(|r| r.id == id)
}

/// The membership row current on `today`: the latest `joined_on`.
pub fn current_membership_row(rows: &[MembershipRow], today: Date) -> Option<&MembershipRow> {
    rows.iter()
        .filter(|r| !r.deleted)
        .filter_map(|r| Some((r, Membership::try_from(r).ok()?)))
        .filter(|(_, m)| m.is_current(today))
        .max_by_key(|(_, m)| m.joined_on)
        .map(|(r, _)| r)
}

/// Progress from the current rank, or `None` without one. Tombstones and
/// unparseable rows are skipped.
pub fn progress_from_rows<'a>(
    ranks: &'a [RankRow],
    memberships: &[MembershipRow],
    sessions: &[SessionRow],
    catalog: &Catalog,
    today: Date,
) -> Option<(&'a RankRow, Progress)> {
    let row = current_rank_row(ranks)?;
    let rank = Rank::try_from(row).ok()?;
    let members: Vec<Membership> = memberships
        .iter()
        .filter(|m| !m.deleted)
        .filter_map(|m| Membership::try_from(m).ok())
        .collect();
    let p = rank_progress(
        &rank,
        &catalog.core_orgs(),
        &members,
        &catalog.requirements,
        sessions.iter().filter_map(session_day),
        today,
    );
    Some((row, p))
}

/// Today in the home dōjō's time zone, or `None` without a usable home row.
pub fn home_today(dojos: &[DojoRow], now: Timestamp) -> Option<Date> {
    let home = dojos
        .iter()
        .filter(|d| !d.deleted)
        .find(|d| d.id == HOME_DOJO_ID)
        .or_else(|| dojos.iter().find(|d| d.is_home && !d.deleted))?;
    let tz = TimeZone::get(&home.timezone).ok()?;
    Some(local_date(now, &tz))
}

/// Why [`change_membership`] refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MembershipChangeError {
    /// Already a member of that organization on that date.
    Unchanged,
    /// Another membership starts after that date.
    Overlaps { joined_on: String },
}

impl fmt::Display for MembershipChangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unchanged => f.write_str("already a member of that organization"),
            Self::Overlaps { joined_on } => {
                write!(f, "another membership starts later, on {joined_on}")
            }
        }
    }
}

impl std::error::Error for MembershipChangeError {}

/// Rows to write to switch to `org_id` on `on`: every membership still open
/// on `on` gets `left_on = on`, then a new row `new_id` joins. Ranks and
/// earlier memberships are untouched (DESIGN §6). `updated_at` is left for
/// the store to set.
pub fn change_membership(
    rows: &[MembershipRow],
    org_id: &str,
    dojo_id: Option<&str>,
    on: Date,
    new_id: String,
) -> Result<Vec<MembershipRow>, MembershipChangeError> {
    let open: Vec<(&MembershipRow, Membership)> = rows
        .iter()
        .filter(|r| !r.deleted)
        .filter_map(|r| Some((r, Membership::try_from(r).ok()?)))
        .filter(|(_, m)| m.left_on.is_none_or(|l| l > on))
        .collect();
    if let Some((r, _)) = open.iter().find(|(_, m)| m.joined_on > on) {
        return Err(MembershipChangeError::Overlaps {
            joined_on: r.joined_on.clone(),
        });
    }
    if open.iter().any(|(_, m)| m.org_id == org_id) {
        return Err(MembershipChangeError::Unchanged);
    }
    let on_s = on.to_string();
    let mut out: Vec<MembershipRow> = open
        .into_iter()
        .map(|(r, _)| MembershipRow {
            left_on: Some(on_s.clone()),
            ..r.clone()
        })
        .collect();
    out.push(MembershipRow {
        id: new_id,
        org_id: org_id.to_owned(),
        dojo_id: dojo_id.map(str::to_owned),
        joined_on: on_s,
        left_on: None,
        updated_at: String::new(),
        deleted: false,
    });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::{CountMode, CountsFrom, RequirementStatus};

    const ID1: &str = "019b2a3c-4d5e-7f00-8a1b-000000000001";
    const ID2: &str = "019b2a3c-4d5e-7f00-8a1b-000000000002";
    const ID3: &str = "019b2a3c-4d5e-7f00-8a1b-000000000003";

    fn rank(id: &str, rank: &str, on: &str) -> RankRow {
        RankRow {
            id: id.into(),
            rank: rank.into(),
            awarded_on: on.into(),
            org_id: Some("hombu".into()),
            registered_on: None,
            notes: None,
            days_before_app: 0,
            updated_at: String::new(),
            deleted: false,
        }
    }

    fn member(id: &str, org: &str, joined: &str, left: Option<&str>) -> MembershipRow {
        MembershipRow {
            id: id.into(),
            org_id: org.into(),
            dojo_id: None,
            joined_on: joined.into(),
            left_on: left.map(Into::into),
            updated_at: String::new(),
            deleted: false,
        }
    }

    fn catalog() -> Catalog {
        let org = |id: &str, parent: Option<&str>| CatalogOrg {
            id: id.into(),
            name: id.to_uppercase(),
            url: None,
            parent_id: parent.map(Into::into),
        };
        let req = |org: &str, min_days| Requirement {
            org_id: org.into(),
            rank: "sandan".into(),
            min_days: Some(min_days),
            min_months: None,
            count_mode: CountMode::Days,
            counts_from: CountsFrom::Awarded,
            status: RequirementStatus::Verified,
            source_url: None,
        };
        Catalog {
            orgs: vec![org("hombu", None), org("other", None)],
            requirements: vec![req("hombu", 300), req("other", 500)],
        }
    }

    #[test]
    fn current_rank_latest_then_highest() {
        let mut rows = vec![
            rank(ID1, "shodan", "2020-01-01"),
            rank(ID2, "nidan", "2024-01-01"),
            rank(ID3, "ikkyu", "2024-01-01"),
        ];
        assert_eq!(current_rank_row(&rows).unwrap().id, ID2);
        rows[1].deleted = true;
        assert_eq!(current_rank_row(&rows).unwrap().id, ID3);
        rows[2].awarded_on = "bad".into();
        assert_eq!(current_rank_row(&rows).unwrap().id, ID1);
    }

    #[test]
    fn row_conversion_rejects_bad_values() {
        let mut r = rank(ID1, "nidan", "2024-01-01");
        r.days_before_app = -1;
        assert_eq!(Rank::try_from(&r).unwrap_err().kind, "days_before_app");
        let m = member(ID1, "hombu", "2024-1-1", None);
        assert_eq!(Membership::try_from(&m).unwrap_err().kind, "joined_on");
    }

    #[test]
    fn catalog_parses_api_shape() {
        let body = r#"{"ok":true,"orgs":[{"id":"a","name":"A","url":null,"parent_id":null}],
            "requirements":[{"org_id":"a","rank":"shodan","min_days":70,"min_months":null,
            "count_mode":"days","counts_from":"awarded","status":"verified",
            "source_url":"https://x","other":{"min_age":15}}]}"#;
        let c: Catalog = serde_json::from_str(body).unwrap();
        assert_eq!(c.org_name("a"), "A");
        assert_eq!(c.org_name("zz"), "zz");
        assert_eq!(c.requirements[0].min_days, Some(70));
        let again: Catalog = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(again, c);
    }

    #[test]
    fn home_today_uses_home_timezone() {
        let dojo = DojoRow {
            id: HOME_DOJO_ID.into(),
            name: "Home".into(),
            city: None,
            timezone: "Asia/Tokyo".into(),
            is_home: true,
            lat: None,
            lon: None,
            radius_m: None,
            updated_at: String::new(),
            deleted: false,
        };
        let now: Timestamp = "2026-01-01T20:00:00Z".parse().unwrap();
        assert_eq!(home_today(&[dojo], now), Some(date(2026, 1, 2)));
        assert_eq!(home_today(&[], now), None);
    }

    /// Changing organization closes the old membership, keeps it, and never
    /// touches ranks; progress switches to the new org's rules.
    #[test]
    fn org_change_keeps_history() {
        let ranks = vec![rank(ID1, "nidan", "2024-01-01")];
        let before = ranks.clone();
        let mut ms = vec![member(ID2, "hombu", "2023-01-01", None)];
        let today = date(2025, 6, 1);
        let c = catalog();
        let p = progress_from_rows(&ranks, &ms, &[], &c, today).unwrap().1;
        assert_eq!(p.target_days, Some(300));

        let on = date(2025, 3, 1);
        let writes = change_membership(&ms, "other", None, on, ID3.into()).unwrap();
        assert_eq!(writes.len(), 2);
        assert_eq!(writes[0].id, ID2);
        assert_eq!(writes[0].joined_on, "2023-01-01");
        assert_eq!(writes[0].left_on.as_deref(), Some("2025-03-01"));
        assert_eq!(writes[1].org_id, "other");
        assert_eq!(writes[1].joined_on, "2025-03-01");
        for w in writes {
            match ms.iter_mut().find(|m| m.id == w.id) {
                Some(m) => *m = w,
                None => ms.push(w),
            }
        }
        assert_eq!(ms.len(), 2);
        assert_eq!(ranks, before);
        let p = progress_from_rows(&ranks, &ms, &[], &c, today).unwrap().1;
        assert_eq!(p.org_id.as_deref(), Some("other"));
        assert_eq!(p.target_days, Some(500));
        assert_eq!(current_membership_row(&ms, today).unwrap().id, ID3);
        assert_eq!(
            current_membership_row(&ms, date(2024, 1, 1)).unwrap().id,
            ID2
        );

        assert_eq!(
            change_membership(&ms, "other", None, today, ID1.into()),
            Err(MembershipChangeError::Unchanged)
        );
        assert!(matches!(
            change_membership(&ms, "hombu", None, date(2025, 2, 1), ID1.into()),
            Err(MembershipChangeError::Overlaps { .. })
        ));
    }
}
