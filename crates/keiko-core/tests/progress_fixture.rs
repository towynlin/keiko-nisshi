//! The shared rank-progress fixture, computed from rows as the PWA does.
//! keiko-server's `tests/ranks.rs` checks `/api/progress` against the same file.

use keiko_core::sync::{Change, MembershipRow, RankRow, SessionRow};
use keiko_core::{Catalog, progress_from_rows};
use serde_json::Value;

#[test]
fn client_progress_matches_fixture() {
    let f: Value = serde_json::from_str(include_str!("fixtures/progress.json")).unwrap();
    let changes: Vec<Change> = serde_json::from_value(f["changes"].clone()).unwrap();
    let (mut ranks, mut members, mut sessions) = (
        Vec::<RankRow>::new(),
        Vec::<MembershipRow>::new(),
        Vec::<SessionRow>::new(),
    );
    for c in changes {
        match c {
            Change::Ranks(r) => ranks.push(r),
            Change::Memberships(m) => members.push(m),
            Change::Sessions(s) => sessions.push(s),
            _ => {}
        }
    }
    let catalog: Catalog = serde_json::from_value(f["requirements"].clone()).unwrap();
    let today = f["today"].as_str().unwrap().parse().unwrap();
    let (row, p) = progress_from_rows(&ranks, &members, &sessions, &catalog, today).unwrap();
    let e = &f["expected"];
    assert_eq!(row.rank, e["rank"]);
    assert_eq!(row.id, e["rank_id"]);
    assert_eq!(p.next_rank, e["next_rank"].as_str());
    assert_eq!(p.org_id.as_deref(), e["org_id"].as_str());
    let req = p.requirement.as_ref().unwrap();
    assert_eq!(req.org_id, e["source_org_id"]);
    assert_eq!(req.count_mode.as_str(), e["count"]["mode"]);
    assert_eq!(p.inherited, e["inherited"]);
    assert_eq!(p.start.to_string(), e["start"]);
    assert_eq!(p.count.total, e["count"]["total"]);
    assert_eq!(
        u32::try_from(row.days_before_app).unwrap(),
        e["count"]["before_app"]
    );
    let by = &e["count"]["by_type"];
    assert_eq!(p.count.by_type.class, by["class"]);
    assert_eq!(p.count.by_type.seminar, by["seminar"]);
    assert_eq!(p.count.by_type.visit, by["visit"]);
    assert_eq!(p.target_days, e["target_days"].as_u64().map(|v| v as u32));
    assert_eq!(p.min_months, e["min_months"].as_u64().map(|v| v as u32));
    assert_eq!(
        p.months_met_on.map(|d| d.to_string()).as_deref(),
        e["months_met_on"].as_str()
    );
    assert_eq!(p.months_elapsed, e["months_elapsed_on_today"]);
    assert_eq!(p.satisfied, e["satisfied_on_today"]);
}
