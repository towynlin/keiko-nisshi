//! Seed loading, `/api/progress`, `/api/requirements`, and rank progress on the home page.

mod common;

use axum::Router;
use common::{LOGIN_TOKEN, ORIGIN, Server, request, start_with_count};
use jiff::civil::date;
use keiko_core::sync::HOME_DOJO_ID;
use keiko_core::{SessionType, Source};
use keiko_server::store::{self, NewMembership, NewRank, NewSession};
use keiko_server::tls::AcmeChallenge;
use keiko_server::web::home::CountConfig;
use keiko_server::{migrate, seed};
use serde_json::Value;

async fn start() -> Server {
    let count = CountConfig::parse(Some("2020-01-01"), Some("7"), Some("999")).unwrap();
    start_with_count(AcmeChallenge::Disabled, Router::new(), count).await
}

async fn cookie(s: &Server) -> String {
    let (status, headers, _) = request(
        s,
        &format!(
            "POST /login HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\nOrigin: {ORIGIN}"
        ),
        &format!("token={LOGIN_TOKEN}"),
    )
    .await;
    assert_eq!(status, 303);
    let set = headers
        .lines()
        .find_map(|l| l.strip_prefix("set-cookie: "))
        .unwrap();
    set.split(';').next().unwrap().to_string()
}

async fn get(s: &Server, path: &str, cookie: Option<&str>) -> (u16, String) {
    let cookie = cookie
        .map(|c| format!("\r\nCookie: {c}"))
        .unwrap_or_default();
    let (status, _, body) = request(s, &format!("GET {path} HTTP/1.1{cookie}"), "").await;
    (status, body)
}

async fn get_json(s: &Server, path: &str, cookie: &str) -> Value {
    let (status, body) = get(s, path, Some(cookie)).await;
    assert_eq!(status, 200, "{body}");
    serde_json::from_str(&body).unwrap()
}

async fn add_nidan(s: &Server) {
    store::insert_rank(
        &s.db,
        &NewRank {
            rank: "nidan",
            awarded_on: date(2025, 1, 10),
            org_id: Some("aikikai-hombu"),
            registered_on: None,
            notes: None,
            days_before_app: 10,
        },
    )
    .await
    .unwrap();
    for (d, t) in [
        (date(2025, 1, 9), SessionType::Class),
        (date(2025, 1, 10), SessionType::Class),
        (date(2025, 1, 10), SessionType::Seminar),
        (date(2025, 2, 1), SessionType::Visit),
    ] {
        let new = NewSession {
            dojo_id: HOME_DOJO_ID,
            session_type: t,
            local_date: d,
            source: Source::Manual,
            started_at: None,
            ended_at: None,
        };
        store::insert_session(&s.db, &new).await.unwrap();
    }
}

async fn counts(s: &Server) -> (i64, i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM organizations), (SELECT COUNT(*) FROM rank_requirements), \
         (SELECT COUNT(*) FROM ranks)",
    )
    .fetch_one(&s.db)
    .await
    .unwrap()
}

#[tokio::test]
async fn seed_loads_idempotently_and_keeps_user_rows() {
    let s = start().await;
    add_nidan(&s).await;
    let before = counts(&s).await;
    assert_eq!(before, (2, 9, 1));
    let seed = seed::embedded().unwrap();
    seed::load(&s.db, &seed).await.unwrap();
    seed::load(&s.db, &seed).await.unwrap();
    migrate(&s.db).await.unwrap();
    assert_eq!(counts(&s).await, before);
    let parent: Option<String> =
        sqlx::query_scalar("SELECT parent_id FROM organizations WHERE id = 'shimbokukai'")
            .fetch_one(&s.db)
            .await
            .unwrap();
    assert_eq!(parent.as_deref(), Some("aikikai-hombu"));
}

#[tokio::test]
async fn apis_need_a_cookie() {
    let s = start().await;
    for path in ["/api/progress", "/api/requirements"] {
        let (status, body) = get(&s, path, None).await;
        assert_eq!(status, 401);
        assert!(body.contains("unauthorized"));
    }
}

#[tokio::test]
async fn progress_without_rank_is_null() {
    let s = start().await;
    let c = cookie(&s).await;
    let v = get_json(&s, "/api/progress", &c).await;
    assert_eq!(v["ok"], true);
    assert!(v["rank"].is_null() && v["progress"].is_null());
}

#[tokio::test]
async fn progress_json_for_seeded_rank() {
    let s = start().await;
    add_nidan(&s).await;
    let c = cookie(&s).await;
    let v = get_json(&s, "/api/progress", &c).await;
    assert_eq!(v["rank"]["rank"], "nidan");
    assert_eq!(v["rank"]["awarded_on"], "2025-01-10");
    let p = &v["progress"];
    assert_eq!(p["next_rank"], "sandan");
    assert_eq!(p["org_id"], "aikikai-hombu");
    assert_eq!(p["source_org_id"], "aikikai-hombu");
    assert_eq!(p["inherited"], false);
    assert_eq!(p["start"], "2025-01-10");
    assert_eq!(p["target_days"], 300);
    assert_eq!(p["min_months"], 24);
    assert_eq!(p["months_met_on"], "2027-01-10");
    assert_eq!(p["satisfied"], false);
    assert_eq!(p["requirement"]["status"], "verified");
    assert_eq!(
        p["requirement"]["source_url"],
        "https://aikikai.or.jp/eng/hombudojo/grading/"
    );
    // 2 distinct days logged since the award, plus 10 before the app.
    assert_eq!(p["count"]["mode"], "days");
    assert_eq!(p["count"]["total"], 12);
    assert_eq!(p["count"]["before_app"], 10);
    assert_eq!(p["count"]["by_type"]["class"], 1);
    assert_eq!(p["count"]["by_type"]["seminar"], 1);
    assert_eq!(p["count"]["by_type"]["visit"], 1);
}

#[tokio::test]
async fn inherited_requirement_is_labeled() {
    let s = start().await;
    add_nidan(&s).await;
    store::insert_membership(
        &s.db,
        &NewMembership {
            org_id: "shimbokukai",
            dojo_id: Some(HOME_DOJO_ID),
            joined_on: date(2024, 6, 1),
            left_on: None,
        },
    )
    .await
    .unwrap();
    let c = cookie(&s).await;
    let v = get_json(&s, "/api/progress", &c).await;
    let p = &v["progress"];
    assert_eq!(p["org_id"], "shimbokukai");
    assert_eq!(p["source_org_id"], "aikikai-hombu");
    assert_eq!(p["inherited"], true);
    let (status, body) = get(&s, "/", Some(&c)).await;
    assert_eq!(status, 200);
    assert!(body.contains("12 / 300 days"), "{body}");
    assert!(body.contains("(inherited, unverified)"), "{body}");
}

#[tokio::test]
async fn home_uses_rank_progress_else_env_counter() {
    let s = start().await;
    let c = cookie(&s).await;
    let (_, body) = get(&s, "/", Some(&c)).await;
    assert!(body.contains(" / 999 days"), "{body}");
    add_nidan(&s).await;
    let (_, body) = get(&s, "/", Some(&c)).await;
    assert!(body.contains("12 / 300 days"), "{body}");
    assert!(body.contains(" / 24 months"), "{body}");
    assert!(!body.contains("999"), "{body}");
    assert!(!body.contains("inherited"), "{body}");
}

#[tokio::test]
async fn requirements_lists_orgs_and_requirements() {
    let s = start().await;
    let c = cookie(&s).await;
    let v = get_json(&s, "/api/requirements", &c).await;
    let orgs = v["orgs"].as_array().unwrap();
    assert_eq!(orgs.len(), 2);
    assert_eq!(orgs[1]["id"], "shimbokukai");
    assert_eq!(orgs[1]["parent_id"], "aikikai-hombu");
    let reqs = v["requirements"].as_array().unwrap();
    let ranks: Vec<&str> = reqs.iter().map(|r| r["rank"].as_str().unwrap()).collect();
    assert_eq!(
        ranks,
        [
            "gokyu", "yonkyu", "sankyu", "nikyu", "ikkyu", "shodan", "nidan", "sandan", "yondan"
        ]
    );
    assert_eq!(reqs[5]["other"]["min_age"], 15);
    assert!(reqs[7].get("other").is_none());
}

/// Production may be at 0003 and dev databases at 0005: 0004 must still apply.
#[tokio::test]
async fn migration_0004_applies_after_0005() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    let tmp = std::env::temp_dir().join(format!("keiko-mig-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir(&tmp).unwrap();
    for e in std::fs::read_dir(&src).unwrap() {
        let p = e.unwrap().path();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        if !name.starts_with("0004") && name.as_str() < "0006" {
            std::fs::copy(&p, tmp.join(p.file_name().unwrap())).unwrap();
        }
    }
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate::Migrator::new(tmp.as_path())
        .await
        .unwrap()
        .run(&db)
        .await
        .unwrap();
    std::fs::remove_dir_all(&tmp).unwrap();
    migrate(&db).await.unwrap();
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE version = 4")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(n, 1);
    sqlx::query("SELECT days_before_app, updated_at, deleted FROM ranks")
        .fetch_all(&db)
        .await
        .unwrap();
}

/// The shared fixture (`keiko-core/tests/fixtures/progress.json`), synced up:
/// `/api/progress` gives the expected numbers, and the client computation on
/// the synced-down rows agrees field for field.
#[tokio::test]
async fn progress_matches_shared_fixture() {
    use keiko_core::sync::{Change, SyncRequest, SyncResponse};
    use keiko_core::{Catalog, home_today, progress_from_rows};

    let f: Value = serde_json::from_str(include_str!(
        "../../keiko-core/tests/fixtures/progress.json"
    ))
    .unwrap();
    let s = start().await;
    let c = cookie(&s).await;
    let sync = |req: SyncRequest| {
        let head = format!(
            "POST /api/sync HTTP/1.1\r\nCookie: {c}\r\nOrigin: {ORIGIN}\r\nContent-Type: application/json"
        );
        let body = serde_json::to_string(&req).unwrap();
        let s = &s;
        async move {
            let (status, _, body) = request(s, &head, &body).await;
            assert_eq!(status, 200, "{body}");
            serde_json::from_str::<SyncResponse>(&body).unwrap()
        }
    };
    let changes: Vec<Change> = serde_json::from_value(f["changes"].clone()).unwrap();
    sync(SyncRequest {
        since: None,
        changes,
    })
    .await;

    // Server.
    let e = &f["expected"];
    let v = get_json(&s, "/api/progress", &c).await;
    assert_eq!(v["rank"]["rank"], e["rank"]);
    assert_eq!(v["rank"]["id"], e["rank_id"]);
    let p = &v["progress"];
    for k in [
        "next_rank",
        "org_id",
        "source_org_id",
        "inherited",
        "start",
        "count",
        "target_days",
        "min_months",
        "months_met_on",
    ] {
        assert_eq!(p[k], e[k], "{k}");
    }

    // The fixture's requirements are what the server serves.
    let reqs = get_json(&s, "/api/requirements", &c).await;
    let catalog: Catalog = serde_json::from_value(reqs.clone()).unwrap();
    let want: Catalog = serde_json::from_value(f["requirements"].clone()).unwrap();
    for o in &want.orgs {
        assert!(catalog.orgs.contains(o), "{o:?}");
    }
    for r in &want.requirements {
        assert!(catalog.requirements.contains(r), "{r:?}");
    }

    // Client, on what a fresh device pulls down, with the server's today.
    let pulled = sync(SyncRequest::default()).await.changes;
    let (mut ranks, mut members, mut sessions, mut dojos) = (vec![], vec![], vec![], vec![]);
    for ch in pulled {
        match ch {
            Change::Ranks(r) => ranks.push(r),
            Change::Memberships(m) => members.push(m),
            Change::Sessions(x) => sessions.push(x),
            Change::Dojos(d) => dojos.push(d),
            _ => {}
        }
    }
    let today = home_today(&dojos, jiff::Timestamp::now()).unwrap();
    let (row, cp) = progress_from_rows(&ranks, &members, &sessions, &catalog, today).unwrap();
    assert_eq!(row.id, e["rank_id"]);
    assert_eq!(cp.org_id.as_deref(), p["org_id"].as_str());
    assert_eq!(cp.inherited, p["inherited"]);
    assert_eq!(cp.start.to_string(), p["start"]);
    assert_eq!(cp.count.total, p["count"]["total"]);
    assert_eq!(cp.count.by_type.class, p["count"]["by_type"]["class"]);
    assert_eq!(cp.count.by_type.seminar, p["count"]["by_type"]["seminar"]);
    assert_eq!(cp.count.by_type.visit, p["count"]["by_type"]["visit"]);
    assert_eq!(cp.months_elapsed, p["months_elapsed"]);
    assert_eq!(cp.satisfied, p["satisfied"]);
}
