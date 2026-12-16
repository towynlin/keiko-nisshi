//! Queries on the DESIGN §6 tables: dōjō, sessions, entries, the question asked at Leave,
//! and ranks, memberships, organizations and requirements.

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use keiko_core::sync::HOME_DOJO_ID;
use keiko_core::{
    EntryKind, Membership, QUESTIONS, Question, RANKS, Rank, Requirement, SessionType, Source,
    pick_question,
};
use sqlx::{SqliteConnection, SqliteExecutor, SqlitePool};

use crate::rfc3339;

/// The single user, until M2 adds accounts.
pub const USER_ID: &str = "me";
/// How many recent prompt keys `pick_question` avoids.
pub const RECENT_PROMPTS: i64 = 5;

/// The home dōjō's timezone, from an IANA name. Errors if the name is unknown.
pub fn home_timezone(name: &str) -> Result<TimeZone, jiff::Error> {
    TimeZone::get(name)
}

/// Insert or update the home dōjō row (`id = 'home'`, `is_home = 1`, not deleted).
/// Bumps `updated_at` only when something changes, so restarts don't resync it.
pub async fn upsert_home_dojo(
    db: &SqlitePool,
    name: &str,
    tz: &TimeZone,
) -> Result<(), sqlx::Error> {
    let tz_name = tz.iana_name().unwrap_or("UTC");
    sqlx::query(
        "INSERT INTO dojos (id, name, timezone, is_home, updated_at) VALUES (?, ?, ?, 1, ?) \
         ON CONFLICT (id) DO UPDATE SET name = excluded.name, timezone = excluded.timezone, \
         is_home = 1, deleted = 0, updated_at = excluded.updated_at \
         WHERE name IS NOT excluded.name OR timezone IS NOT excluded.timezone \
         OR is_home = 0 OR deleted = 1",
    )
    .bind(HOME_DOJO_ID)
    .bind(name)
    .bind(tz_name)
    .bind(crate::now_rfc3339())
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

/// The most recent non-deleted session at `dojo_id`.
pub async fn last_session(
    db: impl SqliteExecutor<'_>,
    dojo_id: &str,
) -> Result<Option<Session>, sqlx::Error> {
    sqlx::query_as::<_, SessionRow>(select_sessions!(
        "WHERE user_id = ? AND dojo_id = ? AND deleted = 0 ORDER BY local_date DESC, \
         COALESCE(started_at, ended_at) DESC, id DESC LIMIT 1"
    ))
    .bind(USER_ID)
    .bind(dojo_id)
    .fetch_optional(db)
    .await?
    .map(session_from_row)
    .transpose()
}

/// The `limit` most recent non-deleted sessions at any dōjō, newest first.
pub async fn recent_sessions(
    db: impl SqliteExecutor<'_>,
    limit: i64,
) -> Result<Vec<Session>, sqlx::Error> {
    sqlx::query_as::<_, SessionRow>(select_sessions!(
        "WHERE user_id = ? AND deleted = 0 ORDER BY local_date DESC, \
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

/// One non-deleted session by id.
pub async fn session(
    db: impl SqliteExecutor<'_>,
    id: &str,
) -> Result<Option<Session>, sqlx::Error> {
    sqlx::query_as::<_, SessionRow>(select_sessions!(
        "WHERE user_id = ? AND id = ? AND deleted = 0"
    ))
    .bind(USER_ID)
    .bind(id)
    .fetch_optional(db)
    .await?
    .map(session_from_row)
    .transpose()
}

/// (`local_date`, `type`) of every non-deleted session, for `keiko_core::count_days`.
pub async fn session_days(
    db: impl SqliteExecutor<'_>,
) -> Result<Vec<(Date, SessionType)>, sqlx::Error> {
    sqlx::query_as::<_, (String, String)>(
        "SELECT local_date, type FROM sessions WHERE user_id = ? AND deleted = 0",
    )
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
         AND session_id IN (SELECT id FROM sessions WHERE user_id = ? AND deleted = 0 ORDER BY local_date DESC, \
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

/// Body of the most recent non-deleted `intention` entry not on a deleted session.
pub async fn latest_intention(db: impl SqliteExecutor<'_>) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT body FROM entries WHERE kind = ? AND deleted = 0 \
         AND NOT EXISTS (SELECT 1 FROM sessions s WHERE s.id = entries.session_id AND s.deleted = 1) \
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

/// An `organizations` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrgInfo {
    pub id: String,
    pub name: String,
    pub url: Option<String>,
    pub parent_id: Option<String>,
}

/// A `rank_requirements` row: the core requirement plus its `other` JSON checklist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequirementInfo {
    pub requirement: Requirement,
    /// JSON text, e.g. `{"min_age":15}`.
    pub other: Option<String>,
}

/// Insert or update an org's name and url. `parent_id` is left to `set_org_parent`.
pub async fn upsert_org(db: impl SqliteExecutor<'_>, o: &OrgInfo) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO organizations (id, name, url) VALUES (?, ?, ?) \
         ON CONFLICT (id) DO UPDATE SET name = excluded.name, url = excluded.url",
    )
    .bind(&o.id)
    .bind(&o.name)
    .bind(&o.url)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn set_org_parent(
    db: impl SqliteExecutor<'_>,
    id: &str,
    parent_id: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE organizations SET parent_id = ? WHERE id = ?")
        .bind(parent_id)
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// Insert or update a requirement, keyed by (`org_id`, `rank`).
pub async fn upsert_requirement(
    db: impl SqliteExecutor<'_>,
    r: &RequirementInfo,
) -> Result<(), sqlx::Error> {
    let q = &r.requirement;
    sqlx::query(
        "INSERT INTO rank_requirements \
         (org_id, rank, min_days, min_months, count_mode, counts_from, other, source_url, status) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT (org_id, rank) DO UPDATE SET min_days = excluded.min_days, \
         min_months = excluded.min_months, count_mode = excluded.count_mode, \
         counts_from = excluded.counts_from, other = excluded.other, \
         source_url = excluded.source_url, status = excluded.status",
    )
    .bind(&q.org_id)
    .bind(&q.rank)
    .bind(q.min_days)
    .bind(q.min_months)
    .bind(q.count_mode.as_str())
    .bind(q.counts_from.as_str())
    .bind(&r.other)
    .bind(&q.source_url)
    .bind(q.status.as_str())
    .execute(db)
    .await?;
    Ok(())
}

/// Every organization, by id.
pub async fn organizations(db: impl SqliteExecutor<'_>) -> Result<Vec<OrgInfo>, sqlx::Error> {
    let rows: Vec<(String, String, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT id, name, url, parent_id FROM organizations ORDER BY id")
            .fetch_all(db)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, url, parent_id)| OrgInfo {
            id,
            name,
            url,
            parent_id,
        })
        .collect())
}

type RequirementSqlRow = (
    String,
    String,
    Option<u32>,
    Option<u32>,
    String,
    String,
    Option<String>,
    Option<String>,
    String,
);

/// Every requirement, by org and ladder order.
pub async fn requirements(
    db: impl SqliteExecutor<'_>,
) -> Result<Vec<RequirementInfo>, sqlx::Error> {
    let rows: Vec<RequirementSqlRow> = sqlx::query_as(
        "SELECT org_id, rank, min_days, min_months, count_mode, counts_from, other, \
         source_url, status FROM rank_requirements ORDER BY org_id",
    )
    .fetch_all(db)
    .await?;
    let mut out = rows
        .into_iter()
        .map(|r| {
            Ok(RequirementInfo {
                requirement: Requirement {
                    count_mode: decode(&r.4)?,
                    counts_from: decode(&r.5)?,
                    status: decode(&r.8)?,
                    org_id: r.0,
                    rank: r.1,
                    min_days: r.2,
                    min_months: r.3,
                    source_url: r.7,
                },
                other: r.6,
            })
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()?;
    let ladder = |r: &str| RANKS.iter().position(|x| *x == r).unwrap_or(usize::MAX);
    out.sort_by(|a, b| {
        (&a.requirement.org_id, ladder(&a.requirement.rank))
            .cmp(&(&b.requirement.org_id, ladder(&b.requirement.rank)))
    });
    Ok(out)
}

/// Non-deleted memberships.
pub async fn memberships(db: impl SqliteExecutor<'_>) -> Result<Vec<Membership>, sqlx::Error> {
    sqlx::query_as::<_, (String, String, Option<String>)>(
        "SELECT org_id, joined_on, left_on FROM memberships WHERE deleted = 0",
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|(org_id, joined, left)| {
        Ok(Membership {
            org_id,
            joined_on: decode(&joined)?,
            left_on: left.as_deref().map(decode).transpose()?,
        })
    })
    .collect()
}

/// A non-deleted `ranks` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredRank {
    pub id: String,
    pub rank: Rank,
}

/// The current rank, chosen by `keiko_core::current_rank` (latest `awarded_on`,
/// then highest on the ladder), as the PWA does.
pub async fn current_rank(db: impl SqliteExecutor<'_>) -> Result<Option<StoredRank>, sqlx::Error> {
    type Row = (String, String, String, Option<String>, Option<String>, i64);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, rank, awarded_on, registered_on, org_id, days_before_app FROM ranks \
         WHERE user_id = ? AND deleted = 0",
    )
    .bind(USER_ID)
    .fetch_all(db)
    .await?;
    let ranks = rows
        .into_iter()
        .map(|r| {
            Ok(StoredRank {
                rank: Rank {
                    awarded_on: decode(&r.2)?,
                    registered_on: r.3.as_deref().map(decode).transpose()?,
                    org_id: r.4,
                    days_before_app: u32::try_from(r.5)
                        .map_err(|e| sqlx::Error::Decode(Box::new(e)))?,
                    rank: r.1,
                },
                id: r.0,
            })
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()?;
    let Some((id, _)) = keiko_core::current_rank(ranks.iter().map(|r| (r.id.as_str(), &r.rank)))
    else {
        return Ok(None);
    };
    let id = id.to_owned();
    Ok(ranks.into_iter().find(|r| r.id == id))
}

/// A rank to insert. Ranks are normally written through sync; tests use this.
pub struct NewRank<'a> {
    pub rank: &'a str,
    pub awarded_on: Date,
    pub org_id: Option<&'a str>,
    pub registered_on: Option<Date>,
    pub notes: Option<&'a str>,
    pub days_before_app: u32,
}

/// Insert a rank. Returns its new UUIDv7 id.
pub async fn insert_rank(
    db: impl SqliteExecutor<'_>,
    r: &NewRank<'_>,
) -> Result<String, sqlx::Error> {
    let id = uuid::Uuid::now_v7().to_string();
    sqlx::query(
        "INSERT INTO ranks (id, user_id, rank, awarded_on, org_id, registered_on, notes, \
         days_before_app, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(USER_ID)
    .bind(r.rank)
    .bind(r.awarded_on.to_string())
    .bind(r.org_id)
    .bind(r.registered_on.map(|d| d.to_string()))
    .bind(r.notes)
    .bind(r.days_before_app)
    .bind(crate::now_rfc3339())
    .execute(db)
    .await?;
    Ok(id)
}

/// A membership to insert. Normally written through sync; tests use this.
pub struct NewMembership<'a> {
    pub org_id: &'a str,
    pub dojo_id: Option<&'a str>,
    pub joined_on: Date,
    pub left_on: Option<Date>,
}

/// Insert a membership. Returns its new UUIDv7 id.
pub async fn insert_membership(
    db: impl SqliteExecutor<'_>,
    m: &NewMembership<'_>,
) -> Result<String, sqlx::Error> {
    let id = uuid::Uuid::now_v7().to_string();
    sqlx::query(
        "INSERT INTO memberships (id, org_id, dojo_id, joined_on, left_on, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(m.org_id)
    .bind(m.dojo_id)
    .bind(m.joined_on.to_string())
    .bind(m.left_on.map(|d| d.to_string()))
    .bind(crate::now_rfc3339())
    .execute(db)
    .await?;
    Ok(id)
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
