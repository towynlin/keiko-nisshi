//! The one-question write page over PQ TLS.

mod common;

use common::{ORIGIN, Server, TOKEN, request, start};
use keiko_server::tls::AcmeChallenge;
use serde_json::Value;

async fn checkin(s: &Server, event: &str) -> Value {
    let head = format!(
        "POST /api/checkin HTTP/1.1\r\nAuthorization: Bearer {TOKEN}\r\n\
         Content-Type: application/json"
    );
    let (status, _, body) = request(s, &head, &format!(r#"{{"event":"{event}"}}"#)).await;
    assert_eq!(status, 200, "{body}");
    serde_json::from_str(&body).unwrap()
}

/// Leave, then the write link's path and query.
async fn leave(s: &Server) -> (Value, String) {
    let json = checkin(s, "leave").await;
    let url = json["write_url"].as_str().unwrap();
    let path = url.strip_prefix(ORIGIN).unwrap().to_string();
    let sid = json["session_id"].as_str().unwrap();
    assert!(path.starts_with(&format!("/write/{sid}?exp=")), "{path}");
    (json, path)
}

async fn get(s: &Server, path: &str) -> (u16, String) {
    let (status, _, body) = request(s, &format!("GET {path} HTTP/1.1"), "").await;
    (status, body)
}

async fn post(s: &Server, path: &str, form: &str) -> (u16, String) {
    let head = format!(
        "POST {path} HTTP/1.1\r\nOrigin: {ORIGIN}\r\nContent-Type: application/x-www-form-urlencoded"
    );
    let (status, _, body) = request(s, &head, form).await;
    (status, body)
}

/// (kind, body, prompt_key, deleted) of every entry, by kind.
async fn entries(s: &Server) -> Vec<(String, String, Option<String>, bool)> {
    sqlx::query_as("SELECT kind, body, prompt_key, deleted FROM entries ORDER BY kind")
        .fetch_all(&s.db)
        .await
        .unwrap()
}

#[tokio::test]
async fn signed_link_opens_and_saves() {
    let s = start(AcmeChallenge::Disabled).await;
    let (json, path) = leave(&s).await;
    let (status, body) = get(&s, &path).await;
    assert_eq!(status, 200);
    assert!(body.contains(json["question"].as_str().unwrap()));
    assert!(body.contains("Test Dōjō"));
    // The form posts back with the link, so link-only access can save.
    assert!(body.contains(&format!("action=\"{}\"", path.replace('&', "&amp;"))));
    assert!(body.contains("href=\"/style.css\""));

    let (status, body) = post(&s, &path, "reflection=Kept+my+center&intention=Breathe").await;
    assert_eq!(status, 200);
    assert!(body.contains("Saved."));
    assert!(body.contains("Breathe"));
    let key = json["prompt_key"].as_str().unwrap().to_string();
    assert_eq!(
        entries(&s).await,
        vec![
            ("intention".into(), "Breathe".into(), None, false),
            (
                "reflection".into(),
                "Kept my center".into(),
                Some(key),
                false
            ),
        ]
    );

    // Revisit shows the saved text.
    let (_, body) = get(&s, &path).await;
    assert!(body.contains("Kept my center</textarea>"));
    assert!(body.contains("Breathe</textarea>"));

    // The next Arrive returns the new intention.
    sqlx::query("UPDATE sessions SET local_date = '2000-01-01'")
        .execute(&s.db)
        .await
        .unwrap();
    assert_eq!(checkin(&s, "arrive").await["intention"], "Breathe");
}

#[tokio::test]
async fn link_for_other_session_is_refused() {
    let s = start(AcmeChallenge::Disabled).await;
    let (first, path) = leave(&s).await;
    let query = path.split_once('?').unwrap().1.to_string();
    sqlx::query("UPDATE sessions SET local_date = '2000-01-01'")
        .execute(&s.db)
        .await
        .unwrap();
    let second = checkin(&s, "leave").await;
    assert_ne!(second["session_id"], first["session_id"]);
    let other = format!("/write/{}?{query}", second["session_id"].as_str().unwrap());
    assert_eq!(get(&s, &other).await.0, 403);
    assert_eq!(post(&s, &other, "reflection=x").await.0, 403);
    assert_eq!(
        get(
            &s,
            &format!("/write/{}", first["session_id"].as_str().unwrap())
        )
        .await
        .0,
        303
    );
    assert!(entries(&s).await.is_empty());
}

#[tokio::test]
async fn saving_twice_updates_rows() {
    let s = start(AcmeChallenge::Disabled).await;
    let (_, path) = leave(&s).await;
    post(&s, &path, "reflection=one&intention=a").await;
    let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM entries ORDER BY kind")
        .fetch_all(&s.db)
        .await
        .unwrap();
    let (status, _) = post(&s, &path, "reflection=two&intention=b").await;
    assert_eq!(status, 200);
    let after: Vec<(String, String)> = sqlx::query_as("SELECT id, body FROM entries ORDER BY kind")
        .fetch_all(&s.db)
        .await
        .unwrap();
    assert_eq!(
        after,
        vec![(ids[0].clone(), "b".into()), (ids[1].clone(), "two".into())]
    );

    // Clearing a field soft-deletes its row.
    post(&s, &path, "reflection=two&intention=+").await;
    let rows = entries(&s).await;
    assert_eq!(rows.len(), 2);
    assert!(rows[0].3, "intention deleted");
    assert!(!rows[1].3);
}

#[tokio::test]
async fn empty_fields_save_nothing() {
    let s = start(AcmeChallenge::Disabled).await;
    let (_, path) = leave(&s).await;
    let (status, body) = post(&s, &path, "reflection=&intention=+%0D%0A").await;
    assert_eq!(status, 200);
    assert!(body.contains("Saved."));
    assert_eq!(post(&s, &path, "").await.0, 200);
    assert!(entries(&s).await.is_empty());
}

#[tokio::test]
async fn output_is_escaped() {
    let s = start(AcmeChallenge::Disabled).await;
    let (_, path) = leave(&s).await;
    let evil = "%3Cscript%3Ealert(1)%3C%2Fscript%3E%22%26";
    let (_, body) = post(&s, &path, &format!("reflection={evil}&intention={evil}")).await;
    assert!(!body.contains("<script>"));
    assert!(body.contains("&lt;script&gt;alert(1)&lt;/script&gt;&quot;&amp;"));
    let (_, body) = get(&s, &path).await;
    assert!(!body.contains("<script>"));
    assert!(body.contains("&lt;script&gt;"));
}

#[tokio::test]
async fn oversized_field_is_413() {
    let s = start(AcmeChallenge::Disabled).await;
    let (_, path) = leave(&s).await;
    let big = "a".repeat(16 * 1024 + 1);
    assert_eq!(post(&s, &path, &format!("reflection={big}")).await.0, 413);
    let ok = "a".repeat(16 * 1024);
    assert_eq!(post(&s, &path, &format!("reflection={ok}")).await.0, 200);
    assert!(entries(&s).await.len() == 1);
}

#[tokio::test]
async fn unknown_session_is_404_and_style_served() {
    let s = start(AcmeChallenge::Disabled).await;
    let key = keiko_server::auth::LinkKey::new(*common::LINK_KEY);
    let q = keiko_server::auth::link_query(&key, "nope");
    assert_eq!(get(&s, &format!("/write/nope?{q}")).await.0, 404);
    let (status, headers, body) = request(&s, "GET /style.css HTTP/1.1", "").await;
    assert_eq!(status, 200);
    assert!(
        headers
            .to_ascii_lowercase()
            .contains("content-type: text/css")
    );
    assert!(body.contains("textarea"));
}
