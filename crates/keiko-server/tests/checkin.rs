//! Check-in → sessions over real TLS.

mod common;

use common::{Server, TOKEN, request, start};
use keiko_server::tls::AcmeChallenge;
use serde_json::Value;

async fn checkin(s: &Server, event: &str) -> Value {
    let head = format!(
        "POST /api/checkin HTTP/1.1\r\nAuthorization: Bearer {TOKEN}\r\n\
         Content-Type: application/json"
    );
    let (status, _, body) = request(s, &head, &format!(r#"{{"event":"{event}"}}"#)).await;
    assert_eq!(status, 200, "{body}");
    let json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["ok"], true);
    assert_eq!(json["kx_group"], "X25519MLKEM768");
    json
}

/// (id, source, started_at, ended_at), oldest first.
async fn sessions(s: &Server) -> Vec<(String, String, Option<String>, Option<String>)> {
    sqlx::query_as("SELECT id, source, started_at, ended_at FROM sessions ORDER BY id")
        .fetch_all(&s.db)
        .await
        .unwrap()
}

async fn event_session(s: &Server, event_id: &Value) -> Option<String> {
    sqlx::query_scalar("SELECT session_id FROM checkin_events WHERE id = ?")
        .bind(event_id.as_str().unwrap())
        .fetch_one(&s.db)
        .await
        .unwrap()
}

#[tokio::test]
async fn arrive_leave_reopen_close() {
    let s = start(AcmeChallenge::Disabled).await;
    let arrive = checkin(&s, "arrive").await;
    let sid = arrive["session_id"].as_str().unwrap().to_owned();
    assert_eq!(arrive["intention"], Value::Null);
    assert_eq!(arrive["message"], "Have a good class.");
    assert_eq!(
        event_session(&s, &arrive["id"]).await.as_deref(),
        Some(&*sid)
    );

    let leave = checkin(&s, "leave").await;
    assert_eq!(leave["session_id"], sid.as_str());
    let rows = sessions(&s).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1, "arrive");
    assert!(rows[0].2.is_some() && rows[0].3.is_some(), "{rows:?}");
    let (local_date, kind, dojo): (String, String, String) =
        sqlx::query_as("SELECT local_date, type, dojo_id FROM sessions")
            .fetch_one(&s.db)
            .await
            .unwrap();
    assert_eq!(local_date.len(), 10);
    assert_eq!((kind.as_str(), dojo.as_str()), ("class", "home"));

    // Back within 30 minutes: same session, open again.
    let again = checkin(&s, "nfc").await;
    assert_eq!(again["session_id"], sid.as_str());
    let rows = sessions(&s).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].3, None);

    let leave2 = checkin(&s, "leave").await;
    assert_eq!(leave2["session_id"], sid.as_str());
    // Same session, same question.
    assert_eq!(leave2["prompt_key"], leave["prompt_key"]);
    assert!(sessions(&s).await[0].3.is_some());
}

#[tokio::test]
async fn leave_alone_creates_closed_session() {
    let s = start(AcmeChallenge::Disabled).await;
    let leave = checkin(&s, "leave").await;
    let rows = sessions(&s).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, leave["session_id"].as_str().unwrap());
    assert_eq!(rows[0].1, "leave");
    assert_eq!(rows[0].2, None);
    assert!(rows[0].3.is_some());
}

#[tokio::test]
async fn duplicate_arrive_is_noop() {
    let s = start(AcmeChallenge::Disabled).await;
    let a = checkin(&s, "arrive").await;
    let b = checkin(&s, "arrive").await;
    assert_eq!(a["session_id"], b["session_id"]);
    assert_ne!(a["id"], b["id"]);
    assert_eq!(sessions(&s).await.len(), 1);
    let logged: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM checkin_events")
        .fetch_one(&s.db)
        .await
        .unwrap();
    assert_eq!(logged, 2);
}

#[tokio::test]
async fn manual_is_logged_only() {
    let s = start(AcmeChallenge::Disabled).await;
    let m = checkin(&s, "manual").await;
    assert_eq!(m["session_id"], Value::Null);
    assert_eq!(event_session(&s, &m["id"]).await, None);
    assert!(sessions(&s).await.is_empty());
}

#[tokio::test]
async fn arrive_returns_last_intention() {
    let s = start(AcmeChallenge::Disabled).await;
    for (id, body, created, deleted) in [
        ("e1", "old", "2026-12-01T00:00:00.000Z", 0),
        ("e2", "Keep\nthe  center", "2026-12-02T00:00:00.000Z", 0),
        ("e3", "deleted", "2026-12-03T00:00:00.000Z", 1),
    ] {
        sqlx::query(
            "INSERT INTO entries (id, kind, body, created_at, updated_at, deleted) \
             VALUES (?, 'intention', ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(body)
        .bind(created)
        .bind(created)
        .bind(deleted)
        .execute(&s.db)
        .await
        .unwrap();
    }
    let arrive = checkin(&s, "arrive").await;
    assert_eq!(arrive["intention"], "Keep\nthe  center");
    assert_eq!(arrive["message"], "Today: Keep the center");
}

#[tokio::test]
async fn leave_returns_question_and_rotates() {
    let s = start(AcmeChallenge::Disabled).await;
    let first = checkin(&s, "leave").await;
    let key = first["prompt_key"].as_str().unwrap();
    let q = keiko_server::store::question(key).expect("key from the pool");
    assert_eq!(first["question"], q.text);
    assert_eq!(first["message"], q.text);
    let stored: String =
        sqlx::query_scalar("SELECT prompt_key FROM session_prompts WHERE session_id = ?")
            .bind(first["session_id"].as_str().unwrap())
            .fetch_one(&s.db)
            .await
            .unwrap();
    assert_eq!(stored, key);

    // Move that session to yesterday, so the next Leave makes a new one.
    sqlx::query("UPDATE sessions SET local_date = '2000-01-01'")
        .execute(&s.db)
        .await
        .unwrap();
    let second = checkin(&s, "leave").await;
    assert_ne!(second["session_id"], first["session_id"]);
    assert_ne!(second["prompt_key"], first["prompt_key"]);
}
