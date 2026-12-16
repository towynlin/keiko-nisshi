//! `POST /api/sync` (DESIGN §7): apply the client's changes by last-write-wins and
//! return the server's changes since the client's cursor.
//!
//! Every insert or update of a synced table is logged in `change_log` by triggers
//! (`0006_sync.sql`), in the writer's transaction. The cursor is the highest `seq`,
//! base64url (no padding) of its decimal digits.

use std::collections::HashSet;

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use keiko_core::RANKS;
use keiko_core::sync::{
    Change, Cursor, Decision, DojoRow, EntryRow, EventRow, MembershipRow, RankRow, SessionRow,
    SyncResponse, Table, merge,
};
use serde::Deserialize;
use serde_json::Value;
use sqlx::SqliteConnection;

use crate::app::AppState;
use crate::auth::ApiUser;
use crate::store::USER_ID;

/// Larger request bodies get `413`.
pub const MAX_SYNC_BYTES: usize = 1024 * 1024;

/// `keiko_core::sync::SyncRequest`, with changes parsed one at a time so a bad one
/// can be named.
#[derive(Deserialize)]
struct RawRequest {
    #[serde(default)]
    since: Option<Cursor>,
    #[serde(default)]
    changes: Vec<Value>,
}

/// A change the batch was rejected for.
#[derive(Debug)]
pub struct Rejected {
    table: Option<String>,
    id: Option<String>,
    field: Option<&'static str>,
    reason: String,
}

impl Rejected {
    fn new(c: &Change, field: &'static str, reason: &str) -> Self {
        Rejected {
            table: Some(c.table().as_str().to_owned()),
            id: Some(c.id().to_owned()),
            field: Some(field),
            reason: reason.to_owned(),
        }
    }

    fn into_response(self) -> Response {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({
                "ok": false,
                "error": "invalid change",
                "table": self.table,
                "id": self.id,
                "field": self.field,
                "reason": self.reason,
            })),
        )
            .into_response()
    }
}

fn error(status: StatusCode, msg: &str) -> Response {
    (
        status,
        Json(serde_json::json!({ "ok": false, "error": msg })),
    )
        .into_response()
}

pub fn encode_cursor(seq: i64) -> Cursor {
    Cursor(URL_SAFE_NO_PAD.encode(seq.to_string()))
}

pub fn decode_cursor(c: &Cursor) -> Option<i64> {
    let digits = URL_SAFE_NO_PAD.decode(&c.0).ok()?;
    if digits.is_empty() || digits.len() > 18 || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(&digits).ok()?.parse().ok()
}

pub async fn sync(
    _: ApiUser,
    State(state): State<AppState>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let body = match body {
        Ok(b) if b.len() <= MAX_SYNC_BYTES => b,
        Ok(_) => return error(StatusCode::PAYLOAD_TOO_LARGE, "payload too large"),
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return error(StatusCode::PAYLOAD_TOO_LARGE, "payload too large");
        }
        Err(_) => return error(StatusCode::BAD_REQUEST, "bad request"),
    };
    let Ok(raw) = serde_json::from_slice::<RawRequest>(&body) else {
        return error(StatusCode::BAD_REQUEST, "bad request");
    };
    let since = match &raw.since {
        None => 0,
        Some(c) => match decode_cursor(c) {
            Some(n) => n,
            None => return error(StatusCode::BAD_REQUEST, "bad cursor"),
        },
    };
    let mut changes = Vec::with_capacity(raw.changes.len());
    for v in raw.changes {
        let table = v.get("table").and_then(Value::as_str).map(str::to_owned);
        let id = v
            .pointer("/row/id")
            .and_then(Value::as_str)
            .map(str::to_owned);
        match serde_json::from_value::<Change>(v) {
            Ok(c) => changes.push(c),
            Err(e) => {
                return Rejected {
                    table,
                    id,
                    field: None,
                    reason: e.to_string(),
                }
                .into_response();
            }
        }
    }
    for c in &changes {
        if let Err(e) = c.validate() {
            return Rejected {
                table: Some(e.table.as_str().to_owned()),
                id: Some(e.id),
                field: Some(e.field),
                reason: e.reason,
            }
            .into_response();
        }
    }
    let n = changes.len();
    match apply(&state, since, changes).await {
        Ok(Ok(resp)) => {
            tracing::info!(received = n, sent = resp.changes.len(), "sync");
            Json(resp).into_response()
        }
        Ok(Err(rejected)) => rejected.into_response(),
        Err(e) => {
            tracing::error!(error = %e, "sync failed");
            error(StatusCode::INTERNAL_SERVER_ERROR, "storage error")
        }
    }
}

type Key = (Table, String);

/// Apply `changes` and collect the response, in one transaction. A rejected change
/// rolls back the whole batch.
async fn apply(
    state: &AppState,
    since: i64,
    mut changes: Vec<Change>,
) -> Result<Result<SyncResponse, Rejected>, sqlx::Error> {
    // Parents before children, so references within a batch resolve.
    changes.sort_by_key(Change::table);
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    let start = head(&mut tx).await?;
    // A cursor past the head means the database was replaced: send everything.
    let since = if since > start { 0 } else { since };

    let mut taken: HashSet<Key> = HashSet::new();
    let mut lost: Vec<Key> = Vec::new();
    for c in &changes {
        if let Err(r) = check_refs(&mut tx, c).await? {
            return Ok(Err(r));
        }
        let key = (c.table(), c.id().to_owned());
        let local = load(&mut tx, c.table(), c.id()).await?;
        match merge(local.as_ref(), c) {
            Decision::TakeIncoming => {
                upsert(&mut tx, c).await?;
                taken.insert(key);
            }
            Decision::KeepLocal if local.as_ref() != Some(c) => lost.push(key),
            Decision::KeepLocal => {}
        }
    }

    let mut out: Vec<(i64, Key)> = sqlx::query_as::<_, (i64, String, String)>(
        "SELECT seq, tbl, row_id FROM change_log WHERE seq > ?",
    )
    .bind(since)
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .filter_map(|(seq, t, id)| Some((seq, (t.parse().ok()?, id))))
    .collect();
    let listed: HashSet<Key> = out.iter().map(|(_, k)| k.clone()).collect();
    // Losing changes get the server's row back even if the cursor is past it.
    for key in lost {
        if listed.contains(&key) || taken.contains(&key) {
            continue;
        }
        let seq: Option<i64> =
            sqlx::query_scalar("SELECT seq FROM change_log WHERE tbl = ? AND row_id = ?")
                .bind(key.0.as_str())
                .bind(&key.1)
                .fetch_optional(&mut *tx)
                .await?;
        if let Some(seq) = seq {
            out.push((seq, key));
        }
    }
    out.retain(|(_, k)| !taken.contains(k));
    out.sort_by_key(|a| (a.1.0, a.0));
    out.dedup_by(|a, b| a.1 == b.1);

    let mut rows = Vec::with_capacity(out.len());
    for (_, (table, id)) in &out {
        if let Some(c) = load(&mut tx, *table, id).await? {
            rows.push(c);
        }
    }
    let cursor = encode_cursor(head(&mut tx).await?);
    tx.commit().await?;
    Ok(Ok(SyncResponse {
        cursor,
        changes: rows,
    }))
}

/// The highest `seq`, or 0. Rewrites always take a new, higher `seq`.
async fn head(conn: &mut SqliteConnection) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT COALESCE(MAX(seq), 0) FROM change_log")
        .fetch_one(conn)
        .await
}

async fn exists(
    conn: &mut SqliteConnection,
    sql: &'static str,
    id: &str,
) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query_scalar::<_, i64>(sql)
        .bind(id)
        .fetch_optional(conn)
        .await?
        .is_some())
}

const DOJO_EXISTS: &str = "SELECT 1 FROM dojos WHERE id = ?";
const EVENT_EXISTS: &str = "SELECT 1 FROM events WHERE id = ?";
const SESSION_EXISTS: &str = "SELECT 1 FROM sessions WHERE id = ?";
const ORG_EXISTS: &str = "SELECT 1 FROM organizations WHERE id = ?";

/// Referenced rows exist (tombstoned ones count) and the rank is on the ladder.
async fn check_refs(
    conn: &mut SqliteConnection,
    c: &Change,
) -> Result<Result<(), Rejected>, sqlx::Error> {
    let refs: Vec<(&'static str, &'static str, Option<&str>)> = match c {
        Change::Dojos(_) => vec![],
        Change::Events(r) => vec![("dojo_id", DOJO_EXISTS, r.dojo_id.as_deref())],
        Change::Sessions(r) => vec![
            ("dojo_id", DOJO_EXISTS, Some(&r.dojo_id)),
            ("event_id", EVENT_EXISTS, r.event_id.as_deref()),
        ],
        Change::Entries(r) => vec![("session_id", SESSION_EXISTS, r.session_id.as_deref())],
        Change::Ranks(r) => {
            if !RANKS.contains(&r.rank.as_str()) {
                return Ok(Err(Rejected::new(c, "rank", "unknown rank")));
            }
            vec![("org_id", ORG_EXISTS, r.org_id.as_deref())]
        }
        Change::Memberships(r) => vec![
            ("org_id", ORG_EXISTS, Some(&r.org_id)),
            ("dojo_id", DOJO_EXISTS, r.dojo_id.as_deref()),
        ],
    };
    for (field, sql, id) in refs {
        if let Some(id) = id
            && !exists(conn, sql, id).await?
        {
            return Ok(Err(Rejected::new(c, field, "no such row")));
        }
    }
    Ok(Ok(()))
}

fn decode<T: std::str::FromStr>(s: &str) -> Result<T, sqlx::Error>
where
    T::Err: std::error::Error + Send + Sync + 'static,
{
    s.parse()
        .map_err(|e: T::Err| sqlx::Error::Decode(Box::new(e)))
}

type DojoSql = (
    String,
    String,
    Option<String>,
    String,
    bool,
    Option<f64>,
    Option<f64>,
    Option<i64>,
    String,
    bool,
);
type EventSql = (
    String,
    String,
    Option<String>,
    Option<String>,
    String,
    String,
    String,
    bool,
);
type SessionSql = (
    String,
    String,
    Option<String>,
    String,
    Option<String>,
    String,
    String,
    Option<String>,
    Option<String>,
    String,
    bool,
);
type EntrySql = (
    String,
    Option<String>,
    Option<String>,
    String,
    String,
    String,
    String,
    bool,
);
type RankSql = (
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    i64,
    String,
    bool,
);
type MembershipSql = (
    String,
    String,
    Option<String>,
    String,
    Option<String>,
    String,
    bool,
);

/// The stored row as a `Change`, or `None` if there is none.
pub async fn load(
    conn: &mut SqliteConnection,
    table: Table,
    id: &str,
) -> Result<Option<Change>, sqlx::Error> {
    Ok(match table {
        Table::Dojos => sqlx::query_as::<_, DojoSql>(
            "SELECT id, name, city, timezone, is_home, lat, lon, radius_m, updated_at, deleted \
             FROM dojos WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(conn)
        .await?
        .map(|r| {
            Change::Dojos(DojoRow {
                id: r.0,
                name: r.1,
                city: r.2,
                timezone: r.3,
                is_home: r.4,
                lat: r.5,
                lon: r.6,
                radius_m: r.7,
                updated_at: r.8,
                deleted: r.9,
            })
        }),
        Table::Events => sqlx::query_as::<_, EventSql>(
            "SELECT id, name, dojo_id, instructor, starts_on, ends_on, updated_at, deleted \
             FROM events WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(conn)
        .await?
        .map(|r| {
            Change::Events(EventRow {
                id: r.0,
                name: r.1,
                dojo_id: r.2,
                instructor: r.3,
                starts_on: r.4,
                ends_on: r.5,
                updated_at: r.6,
                deleted: r.7,
            })
        }),
        Table::Sessions => sqlx::query_as::<_, SessionSql>(
            "SELECT id, dojo_id, event_id, type, instructor, local_date, source, started_at, \
             ended_at, updated_at, deleted FROM sessions WHERE id = ? AND user_id = ?",
        )
        .bind(id)
        .bind(USER_ID)
        .fetch_optional(conn)
        .await?
        .map(|r| {
            Ok::<_, sqlx::Error>(Change::Sessions(SessionRow {
                session_type: decode(&r.3)?,
                source: decode(&r.6)?,
                id: r.0,
                dojo_id: r.1,
                event_id: r.2,
                instructor: r.4,
                local_date: r.5,
                started_at: r.7,
                ended_at: r.8,
                updated_at: r.9,
                deleted: r.10,
            }))
        })
        .transpose()?,
        Table::Entries => sqlx::query_as::<_, EntrySql>(
            "SELECT id, session_id, prompt_key, kind, body, created_at, updated_at, deleted \
             FROM entries WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(conn)
        .await?
        .map(|r| {
            Ok::<_, sqlx::Error>(Change::Entries(EntryRow {
                kind: decode(&r.3)?,
                id: r.0,
                session_id: r.1,
                prompt_key: r.2,
                body: r.4,
                created_at: r.5,
                updated_at: r.6,
                deleted: r.7,
            }))
        })
        .transpose()?,
        Table::Ranks => sqlx::query_as::<_, RankSql>(
            "SELECT id, rank, awarded_on, org_id, registered_on, notes, days_before_app, \
             updated_at, deleted FROM ranks WHERE id = ? AND user_id = ?",
        )
        .bind(id)
        .bind(USER_ID)
        .fetch_optional(conn)
        .await?
        .map(|r| {
            Change::Ranks(RankRow {
                id: r.0,
                rank: r.1,
                awarded_on: r.2,
                org_id: r.3,
                registered_on: r.4,
                notes: r.5,
                days_before_app: r.6,
                updated_at: r.7,
                deleted: r.8,
            })
        }),
        Table::Memberships => sqlx::query_as::<_, MembershipSql>(
            "SELECT id, org_id, dojo_id, joined_on, left_on, updated_at, deleted \
             FROM memberships WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(conn)
        .await?
        .map(|r| {
            Change::Memberships(MembershipRow {
                id: r.0,
                org_id: r.1,
                dojo_id: r.2,
                joined_on: r.3,
                left_on: r.4,
                updated_at: r.5,
                deleted: r.6,
            })
        }),
    })
}

/// Insert or replace the row. `user_id` is set server-side.
async fn upsert(conn: &mut SqliteConnection, c: &Change) -> Result<(), sqlx::Error> {
    match c {
        Change::Dojos(r) => {
            sqlx::query(
                "INSERT INTO dojos \
                 (id, name, city, timezone, is_home, lat, lon, radius_m, updated_at, deleted) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
                 ON CONFLICT (id) DO UPDATE SET name = excluded.name, city = excluded.city, \
                 timezone = excluded.timezone, is_home = excluded.is_home, lat = excluded.lat, \
                 lon = excluded.lon, radius_m = excluded.radius_m, \
                 updated_at = excluded.updated_at, deleted = excluded.deleted",
            )
            .bind(&r.id)
            .bind(&r.name)
            .bind(&r.city)
            .bind(&r.timezone)
            .bind(r.is_home)
            .bind(r.lat)
            .bind(r.lon)
            .bind(r.radius_m)
            .bind(&r.updated_at)
            .bind(r.deleted)
            .execute(conn)
            .await?;
        }
        Change::Events(r) => {
            sqlx::query(
                "INSERT INTO events \
                 (id, name, dojo_id, instructor, starts_on, ends_on, updated_at, deleted) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?) \
                 ON CONFLICT (id) DO UPDATE SET name = excluded.name, \
                 dojo_id = excluded.dojo_id, instructor = excluded.instructor, \
                 starts_on = excluded.starts_on, ends_on = excluded.ends_on, \
                 updated_at = excluded.updated_at, deleted = excluded.deleted",
            )
            .bind(&r.id)
            .bind(&r.name)
            .bind(&r.dojo_id)
            .bind(&r.instructor)
            .bind(&r.starts_on)
            .bind(&r.ends_on)
            .bind(&r.updated_at)
            .bind(r.deleted)
            .execute(conn)
            .await?;
        }
        Change::Sessions(r) => {
            sqlx::query(
                "INSERT INTO sessions (id, user_id, dojo_id, event_id, type, instructor, \
                 local_date, source, started_at, ended_at, updated_at, deleted) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
                 ON CONFLICT (id) DO UPDATE SET user_id = excluded.user_id, \
                 dojo_id = excluded.dojo_id, event_id = excluded.event_id, type = excluded.type, \
                 instructor = excluded.instructor, local_date = excluded.local_date, \
                 source = excluded.source, started_at = excluded.started_at, \
                 ended_at = excluded.ended_at, updated_at = excluded.updated_at, \
                 deleted = excluded.deleted",
            )
            .bind(&r.id)
            .bind(USER_ID)
            .bind(&r.dojo_id)
            .bind(&r.event_id)
            .bind(r.session_type.as_str())
            .bind(&r.instructor)
            .bind(&r.local_date)
            .bind(r.source.as_str())
            .bind(&r.started_at)
            .bind(&r.ended_at)
            .bind(&r.updated_at)
            .bind(r.deleted)
            .execute(conn)
            .await?;
        }
        Change::Entries(r) => {
            sqlx::query(
                "INSERT INTO entries \
                 (id, session_id, prompt_key, kind, body, created_at, updated_at, deleted) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?) \
                 ON CONFLICT (id) DO UPDATE SET session_id = excluded.session_id, \
                 prompt_key = excluded.prompt_key, kind = excluded.kind, body = excluded.body, \
                 created_at = excluded.created_at, updated_at = excluded.updated_at, \
                 deleted = excluded.deleted",
            )
            .bind(&r.id)
            .bind(&r.session_id)
            .bind(&r.prompt_key)
            .bind(r.kind.as_str())
            .bind(&r.body)
            .bind(&r.created_at)
            .bind(&r.updated_at)
            .bind(r.deleted)
            .execute(conn)
            .await?;
        }
        Change::Ranks(r) => {
            sqlx::query(
                "INSERT INTO ranks (id, user_id, rank, awarded_on, org_id, registered_on, notes, \
                 days_before_app, updated_at, deleted) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
                 ON CONFLICT (id) DO UPDATE SET user_id = excluded.user_id, rank = excluded.rank, \
                 awarded_on = excluded.awarded_on, org_id = excluded.org_id, \
                 registered_on = excluded.registered_on, notes = excluded.notes, \
                 days_before_app = excluded.days_before_app, updated_at = excluded.updated_at, \
                 deleted = excluded.deleted",
            )
            .bind(&r.id)
            .bind(USER_ID)
            .bind(&r.rank)
            .bind(&r.awarded_on)
            .bind(&r.org_id)
            .bind(&r.registered_on)
            .bind(&r.notes)
            .bind(r.days_before_app)
            .bind(&r.updated_at)
            .bind(r.deleted)
            .execute(conn)
            .await?;
        }
        Change::Memberships(r) => {
            sqlx::query(
                "INSERT INTO memberships \
                 (id, org_id, dojo_id, joined_on, left_on, updated_at, deleted) \
                 VALUES (?, ?, ?, ?, ?, ?, ?) \
                 ON CONFLICT (id) DO UPDATE SET org_id = excluded.org_id, \
                 dojo_id = excluded.dojo_id, joined_on = excluded.joined_on, \
                 left_on = excluded.left_on, updated_at = excluded.updated_at, \
                 deleted = excluded.deleted",
            )
            .bind(&r.id)
            .bind(&r.org_id)
            .bind(&r.dojo_id)
            .bind(&r.joined_on)
            .bind(&r.left_on)
            .bind(&r.updated_at)
            .bind(r.deleted)
            .execute(conn)
            .await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_round_trip() {
        for n in [0, 1, 42, 1_000_000_007] {
            assert_eq!(decode_cursor(&encode_cursor(n)), Some(n));
        }
        assert_eq!(encode_cursor(42).0, "NDI");
        for bad in ["", "!!", "LTE", "Kw"] {
            assert_eq!(decode_cursor(&Cursor(bad.into())), None, "{bad}");
        }
    }
}
