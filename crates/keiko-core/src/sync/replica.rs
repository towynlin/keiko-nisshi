//! Client-side replica of the synced tables: rows, outbox and cursor. No I/O.
//!
//! Every mutating call returns the [`Op`]s to persist, in order; the caller
//! applies them in one storage transaction. Invariant: an outbox entry's
//! change is the current row for its `(table, id)`.

use std::collections::BTreeMap;
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

use super::{Change, Cursor, Decision, InvalidChange, SyncRequest, SyncResponse, Table, merge};

/// Push batches stay under this many bytes of change JSON (server limit: 1 MiB).
pub const MAX_BATCH_BYTES: usize = 512 * 1024;

/// An unsynced local change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    pub change: Change,
    /// Why the server rejected it (`422`). Parked: not pushed until retried or edited.
    #[serde(default)]
    pub failed: Option<String>,
}

/// One storage write.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    PutRow(Change),
    PutPending(Pending),
    DeletePending(Table, String),
    SetCursor(Option<Cursor>),
}

type Key = (Table, String);

fn key(c: &Change) -> Key {
    (c.table(), c.id().to_owned())
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Replica {
    rows: BTreeMap<Key, Change>,
    outbox: BTreeMap<Key, Pending>,
    cursor: Option<Cursor>,
}

impl Replica {
    /// Rebuild from storage. Outbox entries override stored rows.
    pub fn load(
        rows: impl IntoIterator<Item = Change>,
        outbox: impl IntoIterator<Item = Pending>,
        cursor: Option<Cursor>,
    ) -> Self {
        let mut r = Replica {
            rows: rows.into_iter().map(|c| (key(&c), c)).collect(),
            outbox: BTreeMap::new(),
            cursor,
        };
        for p in outbox {
            let k = key(&p.change);
            r.rows.insert(k.clone(), p.change.clone());
            r.outbox.insert(k, p);
        }
        r
    }

    /// A row, tombstones included.
    pub fn get(&self, table: Table, id: &str) -> Option<&Change> {
        self.rows.get(&(table, id.to_owned()))
    }

    /// Every row of `table` in ID order, tombstones included.
    pub fn rows(&self, table: Table) -> impl Iterator<Item = &Change> {
        self.rows
            .range((table, String::new())..)
            .take_while(move |((t, _), _)| *t == table)
            .map(|(_, c)| c)
    }

    pub fn cursor(&self) -> Option<&Cursor> {
        self.cursor.as_ref()
    }

    /// Outbox entries waiting to be pushed (not parked).
    pub fn pending(&self) -> usize {
        self.outbox.values().filter(|p| p.failed.is_none()).count()
    }

    /// Parked outbox entries.
    pub fn failed(&self) -> impl Iterator<Item = &Pending> {
        self.outbox.values().filter(|p| p.failed.is_some())
    }

    /// A local write. Sets `updated_at` to `now`, or 1 ms past the stored
    /// row's if that is not earlier, so the write wins LWW. Validates, then
    /// stores the row and queues it.
    pub fn write(&mut self, mut change: Change, now: &str) -> Result<Vec<Op>, InvalidChange> {
        let k = key(&change);
        let stamp = match self.rows.get(&k) {
            Some(prev) => later(now, prev.updated_at()),
            None => now.to_owned(),
        };
        change.set_updated_at(stamp);
        change.validate()?;
        let p = Pending {
            change: change.clone(),
            failed: None,
        };
        self.rows.insert(k.clone(), change.clone());
        self.outbox.insert(k, p.clone());
        Ok(vec![Op::PutRow(change), Op::PutPending(p)])
    }

    /// Tombstone a row. No ops if it is missing or already deleted.
    pub fn delete(&mut self, table: Table, id: &str, now: &str) -> Result<Vec<Op>, InvalidChange> {
        match self.get(table, id) {
            Some(c) if !c.deleted() => {
                let mut c = c.clone();
                c.set_deleted(true);
                self.write(c, now)
            }
            _ => Ok(vec![]),
        }
    }

    /// The next push: the cursor plus unparked outbox changes, parents
    /// first, under `max_bytes` of JSON (at least one change if any).
    pub fn next_batch(&self, max_bytes: usize) -> SyncRequest {
        let mut size = 0;
        let mut changes = Vec::new();
        for p in self.outbox.values().filter(|p| p.failed.is_none()) {
            let n = p.change.canonical_json().len() + 1;
            if !changes.is_empty() && size + n > max_bytes {
                break;
            }
            size += n;
            changes.push(p.change.clone());
        }
        SyncRequest {
            since: self.cursor.clone(),
            changes,
        }
    }

    /// Apply a `200` to the push of `sent`: drop sent changes from the outbox
    /// unless edited since, merge incoming rows (an incoming winner replaces
    /// any queued change for that row), then store the cursor.
    pub fn apply_response(&mut self, sent: &[Change], resp: SyncResponse) -> Vec<Op> {
        let mut ops = Vec::new();
        for c in sent {
            let k = key(c);
            if self.outbox.get(&k).is_some_and(|p| p.change == *c) {
                self.outbox.remove(&k);
                ops.push(Op::DeletePending(k.0, k.1));
            }
        }
        for c in resp.changes {
            let k = key(&c);
            if merge(self.rows.get(&k), &c) == Decision::TakeIncoming {
                if self.outbox.remove(&k).is_some() {
                    ops.push(Op::DeletePending(k.0, k.1.clone()));
                }
                self.rows.insert(k, c.clone());
                ops.push(Op::PutRow(c));
            }
        }
        self.cursor = Some(resp.cursor);
        ops.push(Op::SetCursor(self.cursor.clone()));
        ops
    }

    /// Park a change the server rejected. `None` if it is not queued.
    pub fn park(&mut self, table: Table, id: &str, reason: &str) -> Option<Vec<Op>> {
        let p = self.outbox.get_mut(&(table, id.to_owned()))?;
        p.failed = Some(reason.to_owned());
        Some(vec![Op::PutPending(p.clone())])
    }

    /// Unpark every parked change.
    pub fn retry_failed(&mut self) -> Vec<Op> {
        self.outbox
            .values_mut()
            .filter(|p| p.failed.is_some())
            .map(|p| {
                p.failed = None;
                Op::PutPending(p.clone())
            })
            .collect()
    }

    /// Forget the cursor so the next sync is a full pull.
    pub fn reset_cursor(&mut self) -> Vec<Op> {
        self.cursor = None;
        vec![Op::SetCursor(None)]
    }
}

/// `now`, or 1 ms past `prev` if `now` is not later.
fn later(now: &str, prev: &str) -> String {
    match (now.parse::<Timestamp>(), prev.parse::<Timestamp>()) {
        (Ok(n), Ok(p)) if n <= p => {
            let t = p
                .saturating_add(SignedDuration::from_millis(1))
                .unwrap_or(p);
            format!("{t:.3}")
        }
        _ => now.to_owned(),
    }
}

/// Wait before retry number `failures` (from 1): 5 s doubling, capped at 5 min.
pub fn backoff(failures: u32) -> Duration {
    let secs = 5u64.saturating_mul(1 << failures.saturating_sub(1).min(16));
    Duration::from_secs(secs.min(300))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::{DojoRow, HOME_DOJO_ID, SessionRow};
    use crate::{SessionType, Source};

    const T0: &str = "2026-12-16T18:00:00.000Z";
    const T1: &str = "2026-12-16T18:00:01.000Z";
    const T2: &str = "2026-12-16T18:00:02.000Z";

    fn id(n: u8) -> String {
        crate::sync::uuid_v7(0x019b_2a3c_4d5e, [n; 10])
    }

    fn session(n: u8, instructor: &str, updated_at: &str) -> Change {
        Change::Sessions(SessionRow {
            id: id(n),
            dojo_id: HOME_DOJO_ID.into(),
            event_id: None,
            session_type: SessionType::Class,
            instructor: Some(instructor.into()),
            local_date: "2026-12-16".into(),
            source: Source::Manual,
            started_at: None,
            ended_at: None,
            updated_at: updated_at.into(),
            deleted: false,
        })
    }

    fn dojo(n: u8) -> Change {
        Change::Dojos(DojoRow {
            id: id(n),
            name: "Dōjō".into(),
            city: None,
            timezone: "America/Los_Angeles".into(),
            is_home: false,
            lat: None,
            lon: None,
            radius_m: None,
            updated_at: String::new(),
            deleted: false,
        })
    }

    fn resp(changes: Vec<Change>) -> SyncResponse {
        SyncResponse {
            cursor: Cursor("c1".into()),
            changes,
        }
    }

    #[test]
    fn write_stamps_queues_and_coalesces() {
        let mut r = Replica::default();
        let ops = r.write(session(1, "a", ""), T1).unwrap();
        assert_eq!(ops.len(), 2);
        assert_eq!(r.get(Table::Sessions, &id(1)).unwrap().updated_at(), T1);
        // An earlier clock still moves updated_at forward.
        r.write(session(1, "b", ""), T0).unwrap();
        let row = r.get(Table::Sessions, &id(1)).unwrap();
        assert_eq!(row.updated_at(), "2026-12-16T18:00:01.001Z");
        assert_eq!(r.pending(), 1);
        assert_eq!(r.next_batch(MAX_BATCH_BYTES).changes, vec![row.clone()]);
    }

    #[test]
    fn write_validates() {
        let mut r = Replica::default();
        let mut c = session(1, "a", "");
        if let Change::Sessions(s) = &mut c {
            s.local_date = "16/12/2026".into();
        }
        assert_eq!(r.write(c, T0).unwrap_err().field, "local_date");
        assert_eq!(r.pending(), 0);
    }

    #[test]
    fn delete_tombstones() {
        let mut r = Replica::default();
        assert!(r.delete(Table::Sessions, &id(1), T0).unwrap().is_empty());
        r.write(session(1, "a", ""), T0).unwrap();
        r.delete(Table::Sessions, &id(1), T1).unwrap();
        let row = r.get(Table::Sessions, &id(1)).unwrap();
        assert!(row.deleted());
        assert_eq!(row.updated_at(), T1);
        assert!(r.delete(Table::Sessions, &id(1), T2).unwrap().is_empty());
    }

    #[test]
    fn batches_parents_first_and_split() {
        let mut r = Replica::default();
        r.write(session(1, "a", ""), T0).unwrap();
        r.write(dojo(2), T0).unwrap();
        let all = r.next_batch(MAX_BATCH_BYTES).changes;
        assert_eq!(
            all.iter().map(Change::table).collect::<Vec<_>>(),
            [Table::Dojos, Table::Sessions]
        );
        assert_eq!(r.next_batch(1).changes.len(), 1);
        r.park(Table::Dojos, &id(2), "unknown").unwrap();
        assert_eq!(
            r.next_batch(MAX_BATCH_BYTES).changes[0].table(),
            Table::Sessions
        );
        assert_eq!((r.pending(), r.failed().count()), (1, 1));
    }

    #[test]
    fn response_clears_sent_and_merges() {
        let mut r = Replica::default();
        r.write(session(1, "mine", ""), T1).unwrap();
        r.write(session(2, "mine", ""), T1).unwrap();
        r.write(session(3, "mine", ""), T1).unwrap();
        let sent = r.next_batch(MAX_BATCH_BYTES).changes;
        // Edited while the push was in flight: stays queued.
        r.write(session(3, "edited", ""), T2).unwrap();
        let ops = r.apply_response(
            &sent,
            resp(vec![
                session(1, "server", T2), // our change lost
                session(3, "server", T0), // older than our edit
                session(4, "other device", T0),
            ]),
        );
        assert_eq!(ops.last(), Some(&Op::SetCursor(Some(Cursor("c1".into())))));
        let instr = |n| match r.get(Table::Sessions, &id(n)) {
            Some(Change::Sessions(s)) => s.instructor.clone().unwrap(),
            _ => panic!(),
        };
        assert_eq!(instr(1), "server");
        assert_eq!(instr(2), "mine");
        assert_eq!(instr(3), "edited");
        assert_eq!(instr(4), "other device");
        assert_eq!(r.pending(), 1);
        assert_eq!(
            r.next_batch(MAX_BATCH_BYTES).since,
            Some(Cursor("c1".into()))
        );
    }

    #[test]
    fn incoming_winner_drops_queued_change() {
        let mut r = Replica::default();
        r.write(session(1, "mine", ""), T0).unwrap();
        r.park(Table::Sessions, &id(1), "bad").unwrap();
        let ops = r.apply_response(&[], resp(vec![session(1, "server", T2)]));
        assert!(ops.contains(&Op::DeletePending(Table::Sessions, id(1))));
        assert_eq!((r.pending(), r.failed().count()), (0, 0));
    }

    #[test]
    fn park_retry_and_load() {
        let mut r = Replica::default();
        assert!(r.park(Table::Sessions, &id(1), "x").is_none());
        r.write(session(1, "a", ""), T0).unwrap();
        r.park(Table::Sessions, &id(1), "unknown org").unwrap();
        assert_eq!(
            r.failed().next().unwrap().failed.as_deref(),
            Some("unknown org")
        );
        assert!(r.next_batch(MAX_BATCH_BYTES).changes.is_empty());
        let loaded = Replica::load(
            r.rows(Table::Sessions).cloned(),
            r.failed().cloned().collect::<Vec<_>>(),
            Some(Cursor("c".into())),
        );
        assert_eq!(loaded.failed().count(), 1);
        assert_eq!(loaded.cursor(), Some(&Cursor("c".into())));
        assert_eq!(r.retry_failed().len(), 1);
        assert_eq!(r.pending(), 1);
        r.reset_cursor();
        assert_eq!(r.cursor(), None);
    }

    #[test]
    fn backoff_doubles_and_caps() {
        assert_eq!(backoff(1), Duration::from_secs(5));
        assert_eq!(backoff(2), Duration::from_secs(10));
        assert_eq!(backoff(7), Duration::from_secs(300));
        assert_eq!(backoff(u32::MAX), Duration::from_secs(300));
    }

    #[test]
    fn pending_round_trips() {
        let p = Pending {
            change: session(1, "a", T0),
            failed: None,
        };
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Pending>(&json).unwrap(), p);
    }
}
