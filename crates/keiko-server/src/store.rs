//! Queries on the DESIGN §6 tables: dōjō, sessions, entries, and the question asked at Leave.

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use keiko_core::{EntryKind, QUESTIONS, Question, SessionType, Source, pick_question};
use sqlx::{SqliteConnection, SqliteExecutor, SqlitePool};

use crate::rfc3339;

/// The single user, until M2 adds accounts.
pub const USER_ID: &str = "me";
/// Fixed id of the home dōjō row.
pub const HOME_DOJO_ID: &str = "home";
/// How many recent prompt keys `pick_question` avoids.
pub const RECENT_PROMPTS: i64 = 5;

/// The home dōjō's timezone, from an IANA name. Errors if the name is unknown.
pub fn home_timezone(name: &str) -> Result<TimeZone, jiff::Error> {
    TimeZone::get(name)
}

/// Insert or update the home dōjō row (`id = 'home'`, `is_home = 1`).
pub async fn upsert_home_dojo(
    db: &SqlitePool,
    name: &str,
    tz: &TimeZone,
) -> Result<(), sqlx::Error> {
    let tz_name = tz.iana_name().unwrap_or("UTC");
    sqlx::query(
        "INSERT INTO dojos (id, name, timezone, is_home) VALUES (?, ?, ?, 1) \
         ON CONFLICT (id) DO UPDATE SET name = excluded.name, timezone = excluded.timezone, \
         is_home = 1",
    )
    .bind(HOME_DOJO_ID)
    .bind(name)
    .bind(tz_name)
    .execute(db)
    .await?;
    Ok(())
}

/// A `sessions` row (the columns M1 uses).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub dojo_id: String,
    pub session_type: SessionType,
    pub local_date: Date,
    pub source: Source,
    pub started_at: Option<Timestamp>,
    pub ended_at: Option<Timestamp>,
}

type SessionRow = (
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
);

/// A static `SELECT` of `SessionRow` columns from `sessions`, followed by `$tail`.
macro_rules! select_sessions {
    ($tail:literal) => {
        concat!(
            "SELECT id, dojo_id, type, local_date, source, started_at, ended_at FROM sessions ",
            $tail
        )
    };
}

fn decode<T: std::str::FromStr>(s: &str) -> Result<T, sqlx::Error>
where
    T::Err: std::error::Error + Send + Sync + 'static,
{
    s.parse()
        .map_err(|e: T::Err| sqlx::Error::Decode(Box::new(e)))
}

fn session_from_row(r: SessionRow) -> Result<Session, sqlx::Error> {
    Ok(Session {
        session_type: decode(&r.2)?,
        local_date: decode(&r.3)?,
        source: decode(&r.4)?,
        started_at: r.5.as_deref().map(decode).transpose()?,
        ended_at: r.6.as_deref().map(decode).transpose()?,
        id: r.0,
        dojo_id: r.1,
    })
}

/// The most recent session at `dojo_id`.
pub async fn last_session(
    db: impl SqliteExecutor<'_>,
    dojo_id: &str,
) -> Result<Option<Session>, sqlx::Error> {
    sqlx::query_as::<_, SessionRow>(select_sessions!(
        "WHERE user_id = ? AND dojo_id = ? ORDER BY local_date DESC, \
         COALESCE(started_at, ended_at) DESC, id DESC LIMIT 1"
    ))
    .bind(USER_ID)
    .bind(dojo_id)
    .fetch_optional(db)
    .await?
    .map(session_from_row)
    .transpose()
}

/// The `limit` most recent sessions at any dōjō, newest first.
pub async fn recent_sessions(
    db: impl SqliteExecutor<'_>,
    limit: i64,
) -> Result<Vec<Session>, sqlx::Error> {
    sqlx::query_as::<_, SessionRow>(select_sessions!(
        "WHERE user_id = ? ORDER BY local_date DESC, \
         COALESCE(started_at, ended_at) DESC, id DESC LIMIT ?"
    ))
    .bind(USER_ID)
    .bind(limit)
    .fetch_all(db)
    .await?
    .into_iter()
    .map(session_from_row)
    .collect()
}

/// One session by id.
pub async fn session(
    db: impl SqliteExecutor<'_>,
    id: &str,
) -> Result<Option<Session>, sqlx::Error> {
    sqlx::query_as::<_, SessionRow>(select_sessions!("WHERE user_id = ? AND id = ?"))
        .bind(USER_ID)
        .bind(id)
        .fetch_optional(db)
        .await?
        .map(session_from_row)
        .transpose()
}

/// (`local_date`, `type`) of every session, for `keiko_core::count_days`.
pub async fn session_days(
    db: impl SqliteExecutor<'_>,
) -> Result<Vec<(Date, SessionType)>, sqlx::Error> {
    sqlx::query_as::<_, (String, String)>("SELECT local_date, type FROM sessions WHERE user_id = ?")
        .bind(USER_ID)
        .fetch_all(db)
        .await?
        .into_iter()
        .map(|(d, t)| Ok((decode(&d)?, decode(&t)?)))
        .collect()
}

/// Ids of the `limit` most recent sessions (as in `recent_sessions`) that have a
/// non-deleted reflection.
pub async fn reflected_recent(
    db: impl SqliteExecutor<'_>,
    limit: i64,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT DISTINCT session_id FROM entries WHERE kind = ? AND deleted = 0 \
         AND session_id IN (SELECT id FROM sessions WHERE user_id = ? ORDER BY local_date DESC, \
         COALESCE(started_at, ended_at) DESC, id DESC LIMIT ?)",
    )
    .bind(EntryKind::Reflection.as_str())
    .bind(USER_ID)
    .bind(limit)
    .fetch_all(db)
    .await
}

/// A session to insert. `updated_at` is set to now.
pub struct NewSession<'a> {
    pub dojo_id: &'a str,
    pub session_type: SessionType,
    pub local_date: Date,
    pub source: Source,
    pub started_at: Option<Timestamp>,
    pub ended_at: Option<Timestamp>,
}

/// Insert a session. Returns its new UUIDv7 id.
pub async fn insert_session(
    db: impl SqliteExecutor<'_>,
    s: &NewSession<'_>,
) -> Result<String, sqlx::Error> {
    let id = uuid::Uuid::now_v7().to_string();
    sqlx::query(
        "INSERT INTO sessions \
         (id, user_id, dojo_id, type, local_date, source, started_at, ended_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(USER_ID)
    .bind(s.dojo_id)
    .bind(s.session_type.as_str())
    .bind(s.local_date.to_string())
    .bind(s.source.as_str())
    .bind(s.started_at.map(rfc3339))
    .bind(s.ended_at.map(rfc3339))
    .bind(crate::now_rfc3339())
    .execute(db)
    .await?;
    Ok(id)
}

/// Set (or clear) a session's `ended_at`, and `updated_at` to now.
pub async fn set_ended_at(
    db: impl SqliteExecutor<'_>,
    id: &str,
    ended_at: Option<Timestamp>,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE sessions SET ended_at = ?, updated_at = ? WHERE id = ?")
        .bind(ended_at.map(rfc3339))
        .bind(crate::now_rfc3339())
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// Body of the most recent non-deleted `intention` entry.
pub async fn latest_intention(db: impl SqliteExecutor<'_>) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT body FROM entries WHERE kind = ? AND deleted = 0 \
         ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .bind(EntryKind::Intention.as_str())
    .fetch_optional(db)
    .await
}

/// A dōjō's name.
pub async fn dojo_name(
    db: impl SqliteExecutor<'_>,
    id: &str,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar("SELECT name FROM dojos WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await
}

/// Body of the session's non-deleted entry of this kind.
pub async fn session_entry(
    db: impl SqliteExecutor<'_>,
    session_id: &str,
    kind: EntryKind,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT body FROM entries WHERE session_id = ? AND kind = ? AND deleted = 0 \
         ORDER BY created_at, id LIMIT 1",
    )
    .bind(session_id)
    .bind(kind.as_str())
    .fetch_optional(db)
    .await
}

/// Set the session's one entry of this kind. A non-empty `body` updates the existing row
/// (deleted or not) or inserts one (UUIDv7); an empty `body` soft-deletes any existing row.
pub async fn set_session_entry(
    conn: &mut SqliteConnection,
    session_id: &str,
    kind: EntryKind,
    prompt_key: Option<&str>,
    body: &str,
) -> Result<(), sqlx::Error> {
    let now = crate::now_rfc3339();
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT id FROM entries WHERE session_id = ? AND kind = ? ORDER BY created_at, id LIMIT 1",
    )
    .bind(session_id)
    .bind(kind.as_str())
    .fetch_optional(&mut *conn)
    .await?;
    match (existing, body.is_empty()) {
        (None, true) => {}
        (Some(id), true) => {
            sqlx::query(
                "UPDATE entries SET deleted = 1, updated_at = ? WHERE id = ? AND deleted = 0",
            )
            .bind(&now)
            .bind(id)
            .execute(&mut *conn)
            .await?;
        }
        (Some(id), false) => {
            sqlx::query(
                "UPDATE entries SET body = ?, prompt_key = ?, deleted = 0, updated_at = ? \
                 WHERE id = ?",
            )
            .bind(body)
            .bind(prompt_key)
            .bind(&now)
            .bind(id)
            .execute(&mut *conn)
            .await?;
        }
        (None, false) => {
            sqlx::query(
                "INSERT INTO entries (id, session_id, prompt_key, kind, body, created_at, updated_at) \
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(uuid::Uuid::now_v7().to_string())
            .bind(session_id)
            .bind(prompt_key)
            .bind(kind.as_str())
            .bind(body)
            .bind(&now)
            .bind(&now)
            .execute(&mut *conn)
            .await?;
        }
    }
    Ok(())
}

/// The question in the pool with this key.
pub fn question(key: &str) -> Option<&'static Question> {
    QUESTIONS.iter().find(|q| q.key == key)
}

/// The question asked at Leave for this session, if any.
pub async fn session_prompt(
    db: impl SqliteExecutor<'_>,
    session_id: &str,
) -> Result<Option<&'static Question>, sqlx::Error> {
    let key: Option<String> =
        sqlx::query_scalar("SELECT prompt_key FROM session_prompts WHERE session_id = ?")
            .bind(session_id)
            .fetch_optional(db)
            .await?;
    Ok(key.as_deref().and_then(question))
}

/// The session's question: the one already asked, or a new pick (avoiding the last
/// `RECENT_PROMPTS` asked) stored in `session_prompts`.
pub async fn ask_question(
    conn: &mut SqliteConnection,
    session_id: &str,
    session_type: SessionType,
) -> Result<&'static Question, sqlx::Error> {
    if let Some(q) = session_prompt(&mut *conn, session_id).await?
        && q.session_type == session_type
    {
        return Ok(q);
    }
    let recent: Vec<String> = sqlx::query_scalar(
        "SELECT prompt_key FROM session_prompts ORDER BY asked_at DESC, rowid DESC LIMIT ?",
    )
    .bind(RECENT_PROMPTS)
    .fetch_all(&mut *conn)
    .await?;
    let recent: Vec<&str> = recent.iter().map(String::as_str).collect();
    let q = pick_question(session_type, &recent);
    sqlx::query(
        "INSERT INTO session_prompts (session_id, prompt_key, asked_at) VALUES (?, ?, ?) \
         ON CONFLICT (session_id) DO UPDATE SET prompt_key = excluded.prompt_key, \
         asked_at = excluded.asked_at",
    )
    .bind(session_id)
    .bind(q.key)
    .bind(crate::now_rfc3339())
    .execute(&mut *conn)
    .await?;
    Ok(q)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_timezone_validates() {
        let tz = home_timezone("America/Los_Angeles").unwrap();
        assert_eq!(tz.iana_name(), Some("America/Los_Angeles"));
        assert!(home_timezone("Not/A_Zone").is_err());
        assert!(home_timezone("").is_err());
    }

    #[test]
    fn every_question_resolves() {
        for q in QUESTIONS {
            assert_eq!(question(q.key), Some(q));
        }
        assert_eq!(question("nope"), None);
    }
}
