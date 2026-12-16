//! `POST /api/sync`: round trips, cursors, LWW, tombstones, server writes, validation.

mod common;

use common::{LOGIN_TOKEN, ORIGIN, Server, TOKEN, request, start};
use keiko_server::store;
use keiko_server::tls::AcmeChallenge;
use serde_json::{Value, json};

const OLD: &str = "2020-01-01T00:00:00.000Z";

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

async fn post(s: &Server, cookie: &str, body: &str) -> (u16, Value) {
    let head = format!(
        "POST /api/sync HTTP/1.1\r\nCookie: {cookie}\r\nOrigin: {ORIGIN}\r\n\
         Content-Type: application/json"
    );
    let (status, _, body) = request(s, &head, body).await;
    (status, serde_json::from_str(&body).unwrap_or(Value::Null))
}

async fn sync(s: &Server, cookie: &str, since: &Value, changes: Value) -> Value {
    let (status, body) = post(
        s,
        cookie,
        &json!({ "since": since, "changes": changes }).to_string(),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    body
}

fn id() -> String {
    uuid::Uuid::now_v7().to_string()
}

fn now() -> String {
    keiko_server::now_rfc3339()
}

fn session(id: &str, updated_at: &str, deleted: bool) -> Value {
    json!({ "table": "sessions", "row": {
        "id": id, "dojo_id": "home", "event_id": null, "type": "class", "instructor": null,
        "local_date": "2026-12-01", "source": "manual", "started_at": null, "ended_at": null,
        "updated_at": updated_at, "deleted": deleted,
    }})
}

fn entry(id: &str, session_id: &str) -> Value {
    json!({ "table": "entries", "row": {
        "id": id, "session_id": session_id, "prompt_key": null, "kind": "reflection",
        "body": "Kept my center.", "created_at": now(), "updated_at": now(), "deleted": false,
    }})
}

fn ids(resp: &Value) -> Vec<(String, String)> {
    resp["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["table"].as_str().unwrap().to_owned(),
                c["row"]["id"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn has(resp: &Value, table: &str, id: &str) -> bool {
    ids(resp).contains(&(table.to_owned(), id.to_owned()))
}

#[tokio::test]
async fn round_trip_from_empty() {
    let s = start(AcmeChallenge::Disabled).await;
    let c = cookie(&s).await;
    let first = sync(&s, &c, &Value::Null, json!([])).await;
    assert_eq!(ids(&first), [("dojos".into(), "home".into())]);
    assert_eq!(first["changes"][0]["row"]["is_home"], true);

    let (sid, eid) = (id(), id());
    let rank = json!({ "table": "ranks", "row": {
        "id": id(), "rank": "nidan", "awarded_on": "2025-01-10", "org_id": "aikikai-hombu",
        "registered_on": null, "notes": null, "days_before_app": 10, "updated_at": now(),
        "deleted": false,
    }});
    let membership = json!({ "table": "memberships", "row": {
        "id": id(), "org_id": "aikikai-hombu", "dojo_id": "home", "joined_on": "2020-01-01",
        "left_on": null, "updated_at": now(), "deleted": false,
    }});
    // Children before parents: the server orders by table.
    let pushed = json!([
        entry(&eid, &sid),
        membership,
        rank,
        session(&sid, &now(), false)
    ]);
    let resp = sync(&s, &c, &first["cursor"], pushed.clone()).await;
    assert_eq!(
        ids(&resp),
        [],
        "the client's own winning changes aren't echoed"
    );
    assert_ne!(resp["cursor"], first["cursor"]);

    // A fresh client gets everything, parents first, exactly as sent.
    let all = sync(&s, &c, &Value::Null, json!([])).await;
    let tables: Vec<String> = ids(&all).into_iter().map(|(t, _)| t).collect();
    assert_eq!(
        tables,
        ["dojos", "sessions", "entries", "ranks", "memberships"]
    );
    for p in pushed.as_array().unwrap() {
        assert!(all["changes"].as_array().unwrap().contains(p), "{p}");
    }
    assert_eq!(all["cursor"], resp["cursor"]);
}

#[tokio::test]
async fn incremental_cursor_and_server_writes() {
    let s = start(AcmeChallenge::Disabled).await;
    let c = cookie(&s).await;
    let first = sync(&s, &c, &Value::Null, json!([])).await;
    let again = sync(&s, &c, &first["cursor"], json!([])).await;
    assert_eq!(ids(&again), []);
    assert_eq!(again["cursor"], first["cursor"]);

    // A restart re-upserts the home dōjō unchanged: no new change.
    let tz = store::home_timezone(common::HOME_TZ).unwrap();
    store::upsert_home_dojo(&s.db, "Test Dōjō", &tz)
        .await
        .unwrap();
    let again = sync(&s, &c, &first["cursor"], json!([])).await;
    assert_eq!(ids(&again), []);

    // A check-in after sync shows up in the next pull.
    let head = format!(
        "POST /api/checkin HTTP/1.1\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json"
    );
    let (status, _, body) = request(&s, &head, r#"{"event":"arrive"}"#).await;
    assert_eq!(status, 200, "{body}");
    let sid = serde_json::from_str::<Value>(&body).unwrap()["session_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let pulled = sync(&s, &c, &first["cursor"], json!([])).await;
    assert_eq!(ids(&pulled), [("sessions".into(), sid.clone())]);
    assert_eq!(pulled["changes"][0]["row"]["source"], "arrive");
    assert_eq!(pulled["changes"][0]["row"]["deleted"], false);

    // Leave updates the same row: it comes back once more, with ended_at.
    let (status, _, _) = request(&s, &head, r#"{"event":"leave"}"#).await;
    assert_eq!(status, 200);
    let next = sync(&s, &c, &pulled["cursor"], json!([])).await;
    assert_eq!(ids(&next), [("sessions".into(), sid.clone())]);
    assert!(next["changes"][0]["row"]["ended_at"].is_string());

    // Writing the reflection page creates entries.
    let path = format!("/write/{sid}");
    let head = format!(
        "POST {path} HTTP/1.1\r\nCookie: {c}\r\nOrigin: {ORIGIN}\r\n\
         Content-Type: application/x-www-form-urlencoded"
    );
    let (status, _, _) = request(&s, &head, "reflection=Breathe&intention=Relax").await;
    assert_eq!(status, 200);
    let written = sync(&s, &c, &next["cursor"], json!([])).await;
    let kinds: Vec<&str> = written["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["row"]["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["reflection", "intention"]);

    // Manual log too.
    let head = format!(
        "POST /log HTTP/1.1\r\nCookie: {c}\r\nOrigin: {ORIGIN}\r\n\
         Content-Type: application/x-www-form-urlencoded"
    );
    let (status, _, _) = request(&s, &head, "date=2026-12-01&count=2").await;
    assert_eq!(status, 303);
    let logged = sync(&s, &c, &written["cursor"], json!([])).await;
    assert_eq!(ids(&logged).len(), 2);
}

#[tokio::test]
async fn last_write_wins() {
    let s = start(AcmeChallenge::Disabled).await;
    let c = cookie(&s).await;
    let sid = id();
    let t1 = now();
    let r = sync(&s, &c, &Value::Null, json!([session(&sid, &t1, false)])).await;
    let cursor = r["cursor"].clone();

    // Newer from the client wins and isn't echoed.
    let mut newer = session(&sid, &now(), false);
    newer["row"]["instructor"] = json!("Visiting sensei");
    let r = sync(&s, &c, &cursor, json!([newer.clone()])).await;
    assert_eq!(ids(&r), []);

    // Older from the client loses; the server's row comes back even though
    // the cursor is past it.
    let mut older = session(&sid, OLD, false);
    older["row"]["instructor"] = json!("Stale");
    let r = sync(&s, &c, &r["cursor"], json!([older])).await;
    assert_eq!(r["changes"], json!([newer]));

    // Resending the stored row is a no-op.
    let r2 = sync(&s, &c, &r["cursor"], json!([newer])).await;
    assert_eq!(ids(&r2), []);
    assert_eq!(r2["cursor"], r["cursor"]);
}

#[tokio::test]
async fn tombstone_hides_session() {
    let s = start(AcmeChallenge::Disabled).await;
    let c = cookie(&s).await;
    let sid = id();
    sync(&s, &c, &Value::Null, json!([session(&sid, &now(), false)])).await;
    assert_eq!(store::session_days(&s.db).await.unwrap().len(), 1);
    assert_eq!(store::recent_sessions(&s.db, 14).await.unwrap().len(), 1);

    let r = sync(&s, &c, &Value::Null, json!([session(&sid, &now(), true)])).await;
    assert!(!has(&r, "sessions", &sid));
    assert!(store::session_days(&s.db).await.unwrap().is_empty());
    assert!(store::recent_sessions(&s.db, 14).await.unwrap().is_empty());
    assert!(store::session(&s.db, &sid).await.unwrap().is_none());
    let (status, _, body) = request(&s, &format!("GET / HTTP/1.1\r\nCookie: {c}"), "").await;
    assert_eq!(status, 200);
    assert!(!body.contains("2026-12-01"), "{body}");

    // The tombstone still syncs to other clients.
    let all = sync(&s, &c, &Value::Null, json!([])).await;
    let row = all["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["row"]["id"] == sid.as_str())
        .unwrap();
    assert_eq!(row["row"]["deleted"], true);
}

#[tokio::test]
async fn invalid_changes_reject_the_batch() {
    let s = start(AcmeChallenge::Disabled).await;
    let c = cookie(&s).await;
    let first = sync(&s, &c, &Value::Null, json!([])).await;
    let (sid, eid) = (id(), id());

    // Unknown session reference: nothing in the batch is stored.
    let body = json!({ "changes": [session(&sid, &now(), false), entry(&eid, &id())] });
    let (status, err) = post(&s, &c, &body.to_string()).await;
    assert_eq!(status, 422, "{err}");
    assert_eq!(err["ok"], false);
    assert_eq!(err["error"], "invalid change");
    assert_eq!(err["table"], "entries");
    assert_eq!(err["id"], eid.as_str());
    assert_eq!(err["field"], "session_id");
    let after = sync(&s, &c, &first["cursor"], json!([])).await;
    assert_eq!(ids(&after), []);
    assert!(store::session(&s.db, &sid).await.unwrap().is_none());

    let rank = |org: &str, rank: &str| {
        json!({ "table": "ranks", "row": {
            "id": eid, "rank": rank, "awarded_on": "2025-01-10", "org_id": org,
            "registered_on": null, "notes": null, "updated_at": now(),
        }})
    };
    for (change, field) in [
        (rank("no-such-org", "nidan"), "org_id"),
        (rank("aikikai-hombu", "kudan"), "rank"),
        (
            {
                let mut s = session(&sid, &now(), false);
                s["row"]["dojo_id"] = json!(id());
                s
            },
            "dojo_id",
        ),
        (
            {
                let mut s = session(&sid, &now(), false);
                s["row"]["local_date"] = json!("2026-02-30");
                s
            },
            "local_date",
        ),
        (
            {
                let mut e = entry(&eid, &sid);
                e["row"]["body"] = json!("x".repeat(64 * 1024 + 1));
                e
            },
            "body",
        ),
    ] {
        let (status, err) = post(&s, &c, &json!({ "changes": [change] }).to_string()).await;
        assert_eq!(status, 422, "{err}");
        assert_eq!(err["field"], field, "{err}");
    }

    // An enum that doesn't parse names the change but no field.
    let mut bad = session(&sid, &now(), false);
    bad["row"]["type"] = json!("party");
    let (status, err) = post(&s, &c, &json!({ "changes": [bad] }).to_string()).await;
    assert_eq!(status, 422, "{err}");
    assert_eq!(err["id"], sid.as_str());
    assert_eq!(err["table"], "sessions");
    assert_eq!(err["field"], Value::Null);
}

#[tokio::test]
async fn auth_cursor_and_size() {
    let s = start(AcmeChallenge::Disabled).await;
    let c = cookie(&s).await;
    let (status, _, body) = request(
        &s,
        "POST /api/sync HTTP/1.1\r\nContent-Type: application/json",
        "{}",
    )
    .await;
    assert_eq!(status, 401, "{body}");
    assert_eq!(body, r#"{"error":"unauthorized","ok":false}"#);

    let head = format!(
        "POST /api/sync HTTP/1.1\r\nCookie: {c}\r\nOrigin: https://evil.example\r\n\
         Content-Type: application/json"
    );
    let (status, _, _) = request(&s, &head, "{}").await;
    assert_eq!(status, 403);

    let (status, err) = post(&s, &c, r#"{"since":"!!"}"#).await;
    assert_eq!(status, 400);
    assert_eq!(err["error"], "bad cursor");
    let (status, err) = post(&s, &c, "not json").await;
    assert_eq!(status, 400);
    assert_eq!(err["error"], "bad request");

    // A cursor past the head (database replaced) gets a full pull.
    let r = sync(&s, &c, &json!("OTk5OTk"), json!([])).await;
    assert!(has(&r, "dojos", "home"));

    let big = format!(r#"{{"changes":[],"pad":"{}"}}"#, "x".repeat(1024 * 1024));
    let (status, err) = post(&s, &c, &big).await;
    assert_eq!(status, 413);
    assert_eq!(err["error"], "payload too large");
}
