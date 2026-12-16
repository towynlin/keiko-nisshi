//! Sync wire types and last-write-wins merge (DESIGN §7). Shared by
//! `POST /api/sync` and the PWA.
//!
//! Wire shape of a change: `{"table": "sessions", "row": {...}}`. Rows carry
//! the DESIGN §6 columns plus `updated_at` and `deleted`, minus `user_id`
//! (set server-side). Timestamps are RFC 3339 UTC with ms and `Z`; dates are
//! `YYYY-MM-DD`.

use core::cmp::Ordering;
use core::fmt;
use core::str::FromStr;

use jiff::Timestamp;
use jiff::civil::Date;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{CountMode, CountsFrom, EntryKind, ParseError, RequirementStatus, SessionType, Source};

pub mod replica;

/// Largest `entries.body` accepted, in bytes.
pub const MAX_ENTRY_BODY_BYTES: usize = 64 * 1024;

/// The ID of the server-created home dōjō; accepted where a dōjō ID is expected.
pub const HOME_DOJO_ID: &str = "home";

macro_rules! serde_str {
    ($($t:ty),+) => {$(
        impl Serialize for $t {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.as_str())
            }
        }
        impl<'de> Deserialize<'de> for $t {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let s = <std::borrow::Cow<'de, str>>::deserialize(d)?;
                s.parse().map_err(serde::de::Error::custom)
            }
        }
    )+};
}

serde_str!(
    SessionType,
    Source,
    EntryKind,
    Table,
    CountMode,
    CountsFrom,
    RequirementStatus
);

/// A synced table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Table {
    Dojos,
    Events,
    Sessions,
    Entries,
    Ranks,
    Memberships,
}

impl Table {
    pub const ALL: &'static [Table] = &[
        Table::Dojos,
        Table::Events,
        Table::Sessions,
        Table::Entries,
        Table::Ranks,
        Table::Memberships,
    ];

    /// The SQL table name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Table::Dojos => "dojos",
            Table::Events => "events",
            Table::Sessions => "sessions",
            Table::Entries => "entries",
            Table::Ranks => "ranks",
            Table::Memberships => "memberships",
        }
    }
}

impl FromStr for Table {
    type Err = ParseError;
    fn from_str(s: &str) -> Result<Self, ParseError> {
        Table::ALL
            .iter()
            .copied()
            .find(|t| t.as_str() == s)
            .ok_or_else(|| ParseError {
                kind: "table",
                value: s.to_owned(),
            })
    }
}

impl fmt::Display for Table {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// `dojos` row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DojoRow {
    pub id: String,
    pub name: String,
    pub city: Option<String>,
    pub timezone: String,
    #[serde(default)]
    pub is_home: bool,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub radius_m: Option<i64>,
    pub updated_at: String,
    #[serde(default)]
    pub deleted: bool,
}

/// `events` row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventRow {
    pub id: String,
    pub name: String,
    pub dojo_id: Option<String>,
    pub instructor: Option<String>,
    pub starts_on: String,
    pub ends_on: String,
    pub updated_at: String,
    #[serde(default)]
    pub deleted: bool,
}

/// `sessions` row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRow {
    pub id: String,
    pub dojo_id: String,
    pub event_id: Option<String>,
    #[serde(rename = "type")]
    pub session_type: SessionType,
    pub instructor: Option<String>,
    pub local_date: String,
    pub source: Source,
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
    pub updated_at: String,
    #[serde(default)]
    pub deleted: bool,
}

/// `entries` row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryRow {
    pub id: String,
    pub session_id: Option<String>,
    pub prompt_key: Option<String>,
    pub kind: EntryKind,
    pub body: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub deleted: bool,
}

/// `ranks` row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RankRow {
    pub id: String,
    /// Glossary key, e.g. `nidan`.
    pub rank: String,
    pub awarded_on: String,
    pub org_id: Option<String>,
    pub registered_on: Option<String>,
    pub notes: Option<String>,
    /// Practice days before the app was used (backfill offset).
    #[serde(default)]
    pub days_before_app: i64,
    pub updated_at: String,
    #[serde(default)]
    pub deleted: bool,
}

/// `memberships` row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MembershipRow {
    pub id: String,
    pub org_id: String,
    pub dojo_id: Option<String>,
    pub joined_on: String,
    pub left_on: Option<String>,
    pub updated_at: String,
    #[serde(default)]
    pub deleted: bool,
}

/// One row of one synced table. Serialized as `{"table": ..., "row": {...}}`;
/// an unknown `table` fails to deserialize.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "table", content = "row", rename_all = "snake_case")]
pub enum Change {
    Dojos(DojoRow),
    Events(EventRow),
    Sessions(SessionRow),
    Entries(EntryRow),
    Ranks(RankRow),
    Memberships(MembershipRow),
}

macro_rules! each_row {
    ($self:expr, $r:ident => $e:expr) => {
        match $self {
            Change::Dojos($r) => $e,
            Change::Events($r) => $e,
            Change::Sessions($r) => $e,
            Change::Entries($r) => $e,
            Change::Ranks($r) => $e,
            Change::Memberships($r) => $e,
        }
    };
}

impl Change {
    pub fn table(&self) -> Table {
        match self {
            Change::Dojos(_) => Table::Dojos,
            Change::Events(_) => Table::Events,
            Change::Sessions(_) => Table::Sessions,
            Change::Entries(_) => Table::Entries,
            Change::Ranks(_) => Table::Ranks,
            Change::Memberships(_) => Table::Memberships,
        }
    }

    pub fn id(&self) -> &str {
        each_row!(self, r => &r.id)
    }

    pub fn updated_at(&self) -> &str {
        each_row!(self, r => &r.updated_at)
    }

    pub fn deleted(&self) -> bool {
        each_row!(self, r => r.deleted)
    }

    fn set_updated_at(&mut self, t: String) {
        each_row!(self, r => r.updated_at = t)
    }

    fn set_deleted(&mut self, d: bool) {
        each_row!(self, r => r.deleted = d)
    }

    /// The change as compact JSON, fields in declaration order. Used to break
    /// `updated_at` ties so both sides pick the same row.
    pub fn canonical_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Check ID shapes, timestamps, dates, timezones and size limits.
    /// Does not check that referenced rows exist.
    pub fn validate(&self) -> Result<(), InvalidChange> {
        let err = |field: &'static str, reason: &str| InvalidChange {
            table: self.table(),
            id: self.id().to_owned(),
            field,
            reason: reason.to_owned(),
        };
        let id_ok = match self {
            Change::Dojos(r) => is_dojo_id(&r.id),
            _ => is_uuid_v7(self.id()),
        };
        if !id_ok {
            return Err(err("id", "not a UUIDv7"));
        }
        if !is_timestamp(self.updated_at()) {
            return Err(err("updated_at", "not RFC 3339 UTC with ms"));
        }
        let ts = |field, v: &Option<String>| match v {
            Some(v) if !is_timestamp(v) => Err(err(field, "not RFC 3339 UTC with ms")),
            _ => Ok(()),
        };
        let date = |field, v: &str| parse_date(v).ok_or_else(|| err(field, "not YYYY-MM-DD"));
        let opt_date = |field, v: &Option<String>| v.as_deref().map(|v| date(field, v)).transpose();
        let uuid = |field, v: &Option<String>| match v {
            Some(v) if !is_uuid_v7(v) => Err(err(field, "not a UUIDv7")),
            _ => Ok(()),
        };
        let dojo = |field, v: Option<&str>| match v {
            Some(v) if !is_dojo_id(v) => Err(err(field, "not a dōjō ID")),
            _ => Ok(()),
        };
        let org = |field, v: Option<&str>| match v {
            Some(v) if !is_slug(v) => Err(err(field, "not an organization ID")),
            _ => Ok(()),
        };
        match self {
            Change::Dojos(r) => {
                if jiff::tz::TimeZone::get(&r.timezone).is_err() {
                    return Err(err("timezone", "unknown IANA time zone"));
                }
            }
            Change::Events(r) => {
                dojo("dojo_id", r.dojo_id.as_deref())?;
                if date("ends_on", &r.ends_on)? < date("starts_on", &r.starts_on)? {
                    return Err(err("ends_on", "before starts_on"));
                }
            }
            Change::Sessions(r) => {
                dojo("dojo_id", Some(&r.dojo_id))?;
                uuid("event_id", &r.event_id)?;
                date("local_date", &r.local_date)?;
                ts("started_at", &r.started_at)?;
                ts("ended_at", &r.ended_at)?;
            }
            Change::Entries(r) => {
                uuid("session_id", &r.session_id)?;
                if !is_timestamp(&r.created_at) {
                    return Err(err("created_at", "not RFC 3339 UTC with ms"));
                }
                if r.body.len() > MAX_ENTRY_BODY_BYTES {
                    return Err(err("body", "too long"));
                }
            }
            Change::Ranks(r) => {
                if !is_slug(&r.rank) {
                    return Err(err("rank", "not a glossary key"));
                }
                date("awarded_on", &r.awarded_on)?;
                opt_date("registered_on", &r.registered_on)?;
                org("org_id", r.org_id.as_deref())?;
                if r.days_before_app < 0 {
                    return Err(err("days_before_app", "negative"));
                }
            }
            Change::Memberships(r) => {
                org("org_id", Some(&r.org_id))?;
                dojo("dojo_id", r.dojo_id.as_deref())?;
                let joined = date("joined_on", &r.joined_on)?;
                if opt_date("left_on", &r.left_on)?.is_some_and(|l| l < joined) {
                    return Err(err("left_on", "before joined_on"));
                }
            }
        }
        Ok(())
    }
}

/// A row type of one synced table: converts to and from [`Change`].
pub trait SyncedRow: Clone + Into<Change> {
    const TABLE: Table;
    /// The row inside `c`, if `c` is of this table.
    fn from_change(c: &Change) -> Option<&Self>;
}

macro_rules! synced_row {
    ($($row:ident => $variant:ident),+) => {$(
        impl From<$row> for Change {
            fn from(r: $row) -> Change {
                Change::$variant(r)
            }
        }
        impl SyncedRow for $row {
            const TABLE: Table = Table::$variant;
            fn from_change(c: &Change) -> Option<&Self> {
                match c {
                    Change::$variant(r) => Some(r),
                    _ => None,
                }
            }
        }
    )+};
}

synced_row!(
    DojoRow => Dojos,
    EventRow => Events,
    SessionRow => Sessions,
    EntryRow => Entries,
    RankRow => Ranks,
    MembershipRow => Memberships
);

/// Why `Change::validate` rejected a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidChange {
    pub table: Table,
    pub id: String,
    pub field: &'static str,
    pub reason: String,
}

impl fmt::Display for InvalidChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {:?}: {}: {}",
            self.table, self.id, self.field, self.reason
        )
    }
}

impl std::error::Error for InvalidChange {}

/// Which row to keep for one `(table, id)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    KeepLocal,
    TakeIncoming,
}

/// Last-write-wins by `updated_at`. On a tie a tombstone wins, then the
/// greater canonical JSON, so `merge(a, b)` and `merge(b, a)` keep the same
/// row. Identical rows keep local. Callers pair rows by `(table, id)`.
pub fn merge(local: Option<&Change>, incoming: &Change) -> Decision {
    let Some(local) = local else {
        return Decision::TakeIncoming;
    };
    let ord = cmp_timestamps(incoming.updated_at(), local.updated_at())
        .then(incoming.deleted().cmp(&local.deleted()))
        .then_with(|| incoming.canonical_json().cmp(&local.canonical_json()));
    if ord == Ordering::Greater {
        Decision::TakeIncoming
    } else {
        Decision::KeepLocal
    }
}

fn cmp_timestamps(a: &str, b: &str) -> Ordering {
    match (a.parse::<Timestamp>(), b.parse::<Timestamp>()) {
        (Ok(a), Ok(b)) => a.cmp(&b),
        _ => a.cmp(b),
    }
}

/// Opaque position in the server's change sequence.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Cursor(pub String);

/// `POST /api/sync` request body.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SyncRequest {
    #[serde(default)]
    pub since: Option<Cursor>,
    #[serde(default)]
    pub changes: Vec<Change>,
}

/// `POST /api/sync` response body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncResponse {
    pub cursor: Cursor,
    pub changes: Vec<Change>,
}

/// `xxxxxxxx-xxxx-7xxx-yxxx-xxxxxxxxxxxx`, lowercase hex, variant `y` in 8..=b.
pub fn is_uuid_v7(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, &c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_digit() || (b'a'..=b'f').contains(&c),
        })
        && b[14] == b'7'
        && matches!(b[19], b'8' | b'9' | b'a' | b'b')
}

/// A lowercase UUIDv7 from Unix milliseconds and 10 random bytes.
pub fn uuid_v7(unix_ms: u64, rand: [u8; 10]) -> String {
    let mut b = [0u8; 16];
    b[..6].copy_from_slice(&unix_ms.to_be_bytes()[2..]);
    b[6..].copy_from_slice(&rand);
    b[6] = 0x70 | (b[6] & 0x0f);
    b[8] = 0x80 | (b[8] & 0x3f);
    let mut s = String::with_capacity(36);
    for (i, byte) in b.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            s.push('-');
        }
        s.push_str(&format!("{byte:02x}"));
    }
    s
}

/// Unix milliseconds as a sync timestamp (`YYYY-MM-DDTHH:MM:SS.mmmZ`).
/// Out-of-range input clamps to the Unix epoch.
pub fn timestamp_ms(unix_ms: i64) -> String {
    let t = Timestamp::from_millisecond(unix_ms).unwrap_or(Timestamp::UNIX_EPOCH);
    format!("{t:.3}")
}

fn is_dojo_id(s: &str) -> bool {
    s == HOME_DOJO_ID || is_uuid_v7(s)
}

/// Lowercase ASCII key: `[a-z0-9-]+`, e.g. `aikikai-hombu`, `nidan`.
fn is_slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// `YYYY-MM-DDTHH:MM:SS.mmmZ`.
pub fn is_timestamp(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 24
        && b[10] == b'T'
        && b[19] == b'.'
        && b[23] == b'Z'
        && b[20..23].iter().all(u8::is_ascii_digit)
        && s.parse::<Timestamp>().is_ok()
}

pub(crate) fn parse_date(s: &str) -> Option<Date> {
    if s.len() != 10 {
        return None;
    }
    s.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "019b2a3c-4d5e-7f00-8a1b-2c3d4e5f6a7b";
    const ID2: &str = "019b2a3c-4d5e-7f00-9a1b-2c3d4e5f6a7c";

    fn session(updated_at: &str, instructor: Option<&str>, deleted: bool) -> Change {
        Change::Sessions(SessionRow {
            id: ID.into(),
            dojo_id: HOME_DOJO_ID.into(),
            event_id: None,
            session_type: SessionType::Class,
            instructor: instructor.map(Into::into),
            local_date: "2026-12-16".into(),
            source: Source::Manual,
            started_at: Some("2026-12-16T18:00:00.000Z".into()),
            ended_at: None,
            updated_at: updated_at.into(),
            deleted,
        })
    }

    fn all_rows() -> Vec<Change> {
        let t = "2026-12-16T18:00:00.000Z".to_owned();
        vec![
            Change::Dojos(DojoRow {
                id: ID.into(),
                name: "Shimbokukai".into(),
                city: Some("Portland".into()),
                timezone: "America/Los_Angeles".into(),
                is_home: false,
                lat: Some(45.5),
                lon: Some(-122.25),
                radius_m: Some(150),
                updated_at: t.clone(),
                deleted: false,
            }),
            Change::Events(EventRow {
                id: ID.into(),
                name: "Gasshuku".into(),
                dojo_id: Some(HOME_DOJO_ID.into()),
                instructor: Some("Sensei".into()),
                starts_on: "2026-12-16".into(),
                ends_on: "2026-12-18".into(),
                updated_at: t.clone(),
                deleted: false,
            }),
            session(&t, Some("Sensei"), false),
            Change::Entries(EntryRow {
                id: ID.into(),
                session_id: Some(ID2.into()),
                prompt_key: Some("ukemi".into()),
                kind: EntryKind::Reflection,
                body: "Dōjō 一教".into(),
                created_at: t.clone(),
                updated_at: t.clone(),
                deleted: false,
            }),
            Change::Ranks(RankRow {
                id: ID.into(),
                rank: "nidan".into(),
                awarded_on: "2024-05-01".into(),
                org_id: Some("aikikai-hombu".into()),
                registered_on: None,
                notes: None,
                days_before_app: 120,
                updated_at: t.clone(),
                deleted: false,
            }),
            Change::Memberships(MembershipRow {
                id: ID.into(),
                org_id: "shimbokukai".into(),
                dojo_id: None,
                joined_on: "2020-01-01".into(),
                left_on: None,
                updated_at: t,
                deleted: true,
            }),
        ]
    }

    #[test]
    fn uuid_and_timestamp() {
        let id = uuid_v7(0x019b_2a3c_4d5e, [0xff; 10]);
        assert_eq!(id, "019b2a3c-4d5e-7fff-bfff-ffffffffffff");
        assert!(is_uuid_v7(&id));
        assert!(is_uuid_v7(&uuid_v7(1, [0; 10])));
        assert_eq!(timestamp_ms(1_765_908_000_001), "2025-12-16T18:00:00.001Z");
        assert_eq!(timestamp_ms(0), "1970-01-01T00:00:00.000Z");
        assert!(is_timestamp(&timestamp_ms(1_765_908_000_000)));
    }

    #[test]
    fn missing_local_takes_incoming() {
        let c = session("2026-12-16T18:00:00.000Z", None, false);
        assert_eq!(merge(None, &c), Decision::TakeIncoming);
    }

    #[test]
    fn lww_both_directions() {
        let old = session("2026-12-16T18:00:00.000Z", Some("a"), false);
        let new = session("2026-12-16T18:00:00.001Z", Some("b"), false);
        assert_eq!(merge(Some(&old), &new), Decision::TakeIncoming);
        assert_eq!(merge(Some(&new), &old), Decision::KeepLocal);
    }

    #[test]
    fn tie_converges() {
        let a = session("2026-12-16T18:00:00.000Z", Some("a"), false);
        let b = session("2026-12-16T18:00:00.000Z", Some("b"), false);
        let winner = |local: &Change, incoming: &Change| match merge(Some(local), incoming) {
            Decision::KeepLocal => local.clone(),
            Decision::TakeIncoming => incoming.clone(),
        };
        assert_eq!(winner(&a, &b), winner(&b, &a));
        assert_eq!(merge(Some(&a), &a), Decision::KeepLocal);
    }

    #[test]
    fn tombstone_wins_tie() {
        let edit = session("2026-12-16T18:00:00.000Z", Some("zzz"), false);
        let del = session("2026-12-16T18:00:00.000Z", None, true);
        assert_eq!(merge(Some(&edit), &del), Decision::TakeIncoming);
        assert_eq!(merge(Some(&del), &edit), Decision::KeepLocal);
        // A newer edit still beats an older tombstone.
        let later = session("2026-12-16T18:00:01.000Z", None, false);
        assert_eq!(merge(Some(&del), &later), Decision::TakeIncoming);
    }

    #[test]
    fn json_round_trip_every_table() {
        let rows = all_rows();
        let tables: Vec<Table> = rows.iter().map(Change::table).collect();
        assert_eq!(tables, Table::ALL);
        for c in rows {
            c.validate().unwrap();
            let json = serde_json::to_string(&c).unwrap();
            let back: Change = serde_json::from_str(&json).unwrap();
            assert_eq!(back, c);
            assert_eq!(back.table().as_str().parse::<Table>(), Ok(c.table()));
        }
    }

    #[test]
    fn wire_shape() {
        let c = session("2026-12-16T18:00:00.000Z", None, false);
        let v: serde_json::Value = serde_json::to_value(&c).unwrap();
        assert_eq!(v["table"], "sessions");
        assert_eq!(v["row"]["type"], "class");
        assert_eq!(v["row"]["source"], "manual");
        assert_eq!(v["row"]["deleted"], false);
        let req: SyncRequest = serde_json::from_str(r#"{"since":null,"changes":[]}"#).unwrap();
        assert_eq!(req, SyncRequest::default());
        let res = SyncResponse {
            cursor: Cursor("abc".into()),
            changes: vec![],
        };
        assert_eq!(
            serde_json::to_string(&res).unwrap(),
            r#"{"cursor":"abc","changes":[]}"#
        );
    }

    #[test]
    fn deleted_defaults_false() {
        let json = r#"{"table":"memberships","row":{"id":"019b2a3c-4d5e-7f00-8a1b-2c3d4e5f6a7b",
            "org_id":"shimbokukai","joined_on":"2020-01-01","updated_at":"2026-12-16T18:00:00.000Z"}}"#;
        let c: Change = serde_json::from_str(json).unwrap();
        assert!(!c.deleted());
        c.validate().unwrap();
    }

    #[test]
    fn unknown_table_rejected() {
        let json = r#"{"table":"techniques","row":{"id":"x"}}"#;
        assert!(serde_json::from_str::<Change>(json).is_err());
        assert!("techniques".parse::<Table>().is_err());
        let json = r#"{"table":"sessions","row":{"type":"nap"}}"#;
        assert!(serde_json::from_str::<Change>(json).is_err());
    }

    #[test]
    fn validate_rejects() {
        let bad = |c: Change, field: &str| assert_eq!(c.validate().unwrap_err().field, field);
        let mut c = session("2026-12-16T18:00:00.000Z", None, false);
        if let Change::Sessions(r) = &mut c {
            r.id = "019b2a3c-4d5e-4f00-8a1b-2c3d4e5f6a7b".into(); // v4
        }
        bad(c, "id");
        bad(session("2026-12-16T18:00:00Z", None, false), "updated_at");
        bad(
            session("2026-12-16T18:00:00.000+00:00", None, false),
            "updated_at",
        );
        let mut rows = all_rows();
        if let Change::Entries(r) = &mut rows[3] {
            r.body = "x".repeat(MAX_ENTRY_BODY_BYTES + 1);
        }
        bad(rows[3].clone(), "body");
        if let Change::Dojos(r) = &mut rows[0] {
            r.timezone = "Mars/Olympus".into();
        }
        bad(rows[0].clone(), "timezone");
        if let Change::Events(r) = &mut rows[1] {
            r.ends_on = "2026-12-15".into();
        }
        bad(rows[1].clone(), "ends_on");
        if let Change::Ranks(r) = &mut rows[4] {
            r.awarded_on = "2024-5-1".into();
        }
        bad(rows[4].clone(), "awarded_on");
        if let Change::Memberships(r) = &mut rows[5] {
            r.org_id = "Aikikai Hombu".into();
        }
        bad(rows[5].clone(), "org_id");
    }
}
