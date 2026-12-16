//! Offline store: a reactive replica of the synced tables, kept in IndexedDB
//! and synced with `POST /api/sync` (DESIGN §7). Bookkeeping lives in
//! `keiko_core::sync::replica`; storage in [`crate::idb`].
//!
//! # Use
//!
//! `App` calls [`Store::provide`] once. Pages get the `Copy` handle with
//! [`use_store`]. Rows are the `keiko_core::sync` structs (`DojoRow`,
//! `EventRow`, `SessionRow`, `EntryRow`, `RankRow`, `MembershipRow`).
//!
//! - `ready()`: `true` once IndexedDB is loaded. Until then lists are empty
//!   and writes return [`StoreError::NotReady`].
//! - `list::<SessionRow>()`: live rows (no tombstones), ID order (UUIDv7, so
//!   creation order). `get::<SessionRow>(id)`: one live row. Both track, so
//!   read them in a closure or memo.
//! - `put(row)`: create or replace. New rows take `Store::new_id()` (a dōjō
//!   reference may also be `HOME_DOJO_ID`); `updated_at` is set by the store,
//!   so pass `String::new()`. Validated with `Change::validate`; the server
//!   also checks references and org IDs (`GET /api/requirements`).
//! - `delete::<SessionRow>(id)`: tombstone.
//! - `Store::now()`: current sync timestamp, e.g. for `EntryRow::created_at`.
//! - Status: `pending()`, `failed()`, `state()`, `storage_error()`,
//!   `sync_now()`, `retry_failed()`.
//!
//! # Sync
//!
//! Runs after load, on `online`, when the page becomes visible, 2 s after
//! the last local write, and every 5 minutes while visible. Pushes go in
//! batches under 512 KiB until the outbox is empty. Network and server
//! errors back off 5 s doubling to 5 min (write and timer triggers wait;
//! `online`, visibility and `sync_now` don't). `401` stops until the next
//! trigger and keeps the outbox. A `422` parks that change (shown in the
//! header) and pushes the rest; editing the row or `retry_failed()`
//! unparks it.

use std::fmt;
use std::future::Future;
use std::rc::Rc;
use std::time::Duration;

use keiko_core::sync::replica::{MAX_BATCH_BYTES, Op, Pending, Replica, backoff};
use keiko_core::sync::{InvalidChange, SyncedRow, timestamp_ms, uuid_v7};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::api::{self, SyncError};
use crate::idb::Idb;

/// What the sync loop is doing.
#[derive(Debug, Clone, PartialEq)]
pub enum SyncState {
    Loading,
    Idle,
    Syncing,
    /// Network failure; retrying with backoff.
    Offline,
    /// `401`: sign in again. The outbox is kept.
    SignedOut,
    /// Server or protocol error; retrying with backoff.
    Error(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum StoreError {
    NotReady,
    Invalid(InvalidChange),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::NotReady => f.write_str("store not loaded yet"),
            StoreError::Invalid(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for StoreError {}

#[derive(Default)]
struct Ctl {
    running: bool,
    again: bool,
    failures: u32,
    retry_at: f64,
    debounce: Option<TimeoutHandle>,
    retry: Option<TimeoutHandle>,
}

/// Handle to the offline store. See the module docs.
#[derive(Clone, Copy)]
pub struct Store {
    replica: RwSignal<Replica>,
    ready: RwSignal<bool>,
    state: RwSignal<SyncState>,
    storage_error: RwSignal<Option<String>>,
    db: StoredValue<Option<Rc<Idb>>, LocalStorage>,
    ctl: StoredValue<Ctl, LocalStorage>,
}

/// The store from context. Panics outside `App`.
pub fn use_store() -> Store {
    expect_context()
}

fn now_ms() -> f64 {
    js_sys::Date::now()
}

fn visible() -> bool {
    document().visibility_state() == web_sys::VisibilityState::Visible
}

impl Store {
    /// Create the store, put it in context, load it and start syncing.
    pub fn provide() -> Store {
        let s = Store {
            replica: RwSignal::new(Replica::default()),
            ready: RwSignal::new(false),
            state: RwSignal::new(SyncState::Loading),
            storage_error: RwSignal::new(None),
            db: StoredValue::new_local(None),
            ctl: StoredValue::new_local(Ctl::default()),
        };
        provide_context(s);
        if let Ok(p) = window().navigator().storage().persist() {
            spawn_local(async move {
                _ = wasm_bindgen_futures::JsFuture::from(p).await;
            });
        }
        spawn_local(async move {
            match Idb::open().await {
                Ok(db) => {
                    match db.load().await {
                        Ok(r) => s.replica.set(r),
                        Err(e) => s.storage_error.set(Some(e)),
                    }
                    s.db.set_value(Some(Rc::new(db)));
                }
                Err(e) => s.storage_error.set(Some(e)),
            }
            s.ready.set(true);
            s.state.set(SyncState::Idle);
            s.trigger(true);
        });
        _ = window_event_listener(leptos::ev::online, move |_| s.trigger(true));
        _ = window_event_listener(leptos::ev::offline, move |_| {
            if s.state.get_untracked() != SyncState::Syncing {
                s.state.set(SyncState::Offline);
            }
        });
        _ = window_event_listener_untyped("visibilitychange", move |_| {
            if visible() {
                s.trigger(true);
            }
        });
        set_interval(
            move || {
                if visible() {
                    s.trigger(false);
                }
            },
            Duration::from_secs(300),
        );
        s
    }

    /// A new lowercase UUIDv7.
    pub fn new_id() -> String {
        let mut rand = [0u8; 10];
        let ok = window()
            .crypto()
            .is_ok_and(|c| c.get_random_values_with_u8_array(&mut rand).is_ok());
        if !ok {
            rand = rand.map(|_| (js_sys::Math::random() * 256.0) as u8);
        }
        uuid_v7(now_ms() as u64, rand)
    }

    /// Now, as a sync timestamp.
    pub fn now() -> String {
        timestamp_ms(now_ms() as i64)
    }

    pub fn ready(&self) -> bool {
        self.ready.get()
    }

    pub fn list<R: SyncedRow>(&self) -> Vec<R> {
        self.replica.with(|r| {
            r.rows(R::TABLE)
                .filter(|c| !c.deleted())
                .filter_map(R::from_change)
                .cloned()
                .collect()
        })
    }

    #[allow(dead_code, reason = "used by pages from #37")]
    pub fn get<R: SyncedRow>(&self, id: &str) -> Option<R> {
        self.replica.with(|r| {
            r.get(R::TABLE, id)
                .filter(|c| !c.deleted())
                .and_then(R::from_change)
                .cloned()
        })
    }

    pub fn put<R: SyncedRow>(&self, row: R) -> Result<(), StoreError> {
        self.write(|r, now| r.write(row.into(), now))
    }

    #[allow(dead_code, reason = "used by pages from #37")]
    pub fn delete<R: SyncedRow>(&self, id: &str) -> Result<(), StoreError> {
        self.write(|r, now| r.delete(R::TABLE, id, now))
    }

    /// Unsynced changes, not counting parked ones.
    pub fn pending(&self) -> usize {
        self.replica.with(Replica::pending)
    }

    /// Changes the server rejected, with the reason in `failed`.
    pub fn failed(&self) -> Vec<Pending> {
        self.replica.with(|r| r.failed().cloned().collect())
    }

    pub fn state(&self) -> SyncState {
        self.state.get()
    }

    /// Set if IndexedDB could not be opened, read or written. Writes still
    /// sync, but are lost on reload.
    pub fn storage_error(&self) -> Option<String> {
        self.storage_error.get()
    }

    /// Sync now, ignoring backoff.
    pub fn sync_now(&self) {
        self.trigger(true);
    }

    /// Unpark rejected changes and sync.
    pub fn retry_failed(&self) {
        let ops = self
            .replica
            .try_update(Replica::retry_failed)
            .unwrap_or_default();
        spawn_local(self.persist(&ops));
        self.trigger(true);
    }

    fn write(
        self,
        f: impl FnOnce(&mut Replica, &str) -> Result<Vec<Op>, InvalidChange>,
    ) -> Result<(), StoreError> {
        if !self.ready.get_untracked() {
            return Err(StoreError::NotReady);
        }
        let now = Self::now();
        let ops = self
            .replica
            .try_update_untracked(|r| f(r, &now))
            .ok_or(StoreError::NotReady)?
            .map_err(StoreError::Invalid)?;
        if ops.is_empty() {
            return Ok(());
        }
        self.replica.notify();
        spawn_local(self.persist(&ops));
        self.ctl.update_value(|c| {
            if let Some(h) = c.debounce.take() {
                h.clear();
            }
        });
        if let Ok(h) = set_timeout_with_handle(move || self.trigger(false), Duration::from_secs(2))
        {
            self.ctl.update_value(|c| c.debounce = Some(h));
        }
        Ok(())
    }

    /// Queue `ops` in IndexedDB now; resolves when committed.
    fn persist(self, ops: &[Op]) -> impl Future<Output = ()> + use<> {
        let fut = self
            .db
            .with_value(|d| d.as_ref().filter(|_| !ops.is_empty()).map(|d| d.apply(ops)));
        async move {
            if let Some(f) = fut
                && let Err(e) = f.await
            {
                self.storage_error.set(Some(e));
            }
        }
    }

    fn trigger(self, force: bool) {
        if !self.ready.get_untracked() {
            return;
        }
        let go = self
            .ctl
            .try_update_value(|c| {
                if c.running {
                    c.again = true;
                    false
                } else if !force && now_ms() < c.retry_at {
                    false
                } else {
                    c.running = true;
                    true
                }
            })
            .unwrap_or(false);
        if go {
            spawn_local(self.run());
        }
    }

    async fn run(self) {
        loop {
            self.sync_once().await;
            let again = self.ctl.try_update_value(|c| {
                let again = c.again;
                c.again = false;
                c.running = again;
                again
            });
            if again != Some(true) {
                break;
            }
        }
    }

    async fn sync_once(self) {
        self.state.set(SyncState::Syncing);
        let mut reset = false;
        // Bounded so a misbehaving server can't spin us forever.
        for _ in 0..100 {
            let req = self
                .replica
                .with_untracked(|r| r.next_batch(MAX_BATCH_BYTES));
            match api::sync(&req).await {
                Ok(resp) => {
                    let ops = self
                        .replica
                        .try_update(|r| r.apply_response(&req.changes, resp))
                        .unwrap_or_default();
                    self.persist(&ops).await;
                    self.ctl.update_value(|c| {
                        c.failures = 0;
                        c.retry_at = 0.0;
                        if let Some(h) = c.retry.take() {
                            h.clear();
                        }
                    });
                    if req.changes.is_empty() || self.replica.with_untracked(Replica::pending) == 0
                    {
                        self.state.set(SyncState::Idle);
                        return;
                    }
                }
                Err(SyncError::Unauthorized) => {
                    self.state.set(SyncState::SignedOut);
                    return;
                }
                Err(SyncError::BadCursor) if !reset => {
                    reset = true;
                    let ops = self
                        .replica
                        .try_update(Replica::reset_cursor)
                        .unwrap_or_default();
                    self.persist(&ops).await;
                }
                Err(SyncError::Invalid { table, id, reason }) => {
                    match self
                        .replica
                        .try_update(|r| r.park(table, &id, &reason))
                        .flatten()
                    {
                        Some(ops) => self.persist(&ops).await,
                        None => {
                            return self.fail(SyncState::Error(format!("{table} {id}: {reason}")));
                        }
                    }
                }
                Err(SyncError::Network(_)) => return self.fail(SyncState::Offline),
                Err(e) => return self.fail(SyncState::Error(e.to_string())),
            }
        }
        self.fail(SyncState::Error("sync did not finish".into()));
    }

    fn fail(self, state: SyncState) {
        self.state.set(state);
        let wait = self
            .ctl
            .try_update_value(|c| {
                c.failures = c.failures.saturating_add(1);
                let wait = backoff(c.failures);
                c.retry_at = now_ms() + wait.as_millis() as f64;
                if let Some(h) = c.retry.take() {
                    h.clear();
                }
                wait
            })
            .unwrap_or(Duration::from_secs(300));
        if let Ok(h) = set_timeout_with_handle(move || self.trigger(true), wait) {
            self.ctl.update_value(|c| c.retry = Some(h));
        }
    }
}
