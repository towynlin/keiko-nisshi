//! Check-in → session rule (DESIGN §5).

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

use crate::Source;

/// An Arrive or NFC this soon after the previous session ended reopens it.
pub const REOPEN_WINDOW: SignedDuration = SignedDuration::from_mins(30);

/// A check-in event from `POST /api/checkin`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckinEvent {
    Arrive,
    Leave,
    Nfc,
}

impl CheckinEvent {
    /// The `sessions.source` value for a session this event creates.
    pub const fn source(self) -> Source {
        match self {
            CheckinEvent::Arrive => Source::Arrive,
            CheckinEvent::Leave => Source::Leave,
            CheckinEvent::Nfc => Source::Nfc,
        }
    }
}

/// The most recent session at the dōjō.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LastSession<'a> {
    pub id: &'a str,
    pub local_date: Date,
    pub ended_at: Option<Timestamp>,
}

/// What the caller should do with the event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionAction {
    /// Insert a session with these values; the caller supplies the ID.
    /// `ended_at` is set when a Leave had no matching Arrive.
    Create {
        local_date: Date,
        started_at: Option<Timestamp>,
        ended_at: Option<Timestamp>,
    },
    /// Clear `ended_at` on this session.
    Reopen(String),
    /// Set `ended_at` to the event time on this session.
    Close(String),
    /// Duplicate event; change nothing.
    Noop,
}

/// The calendar date of `at` in `tz`.
pub fn local_date(at: Timestamp, tz: &TimeZone) -> Date {
    tz.to_datetime(at).date()
}

/// Decide what a check-in event does to the dōjō's sessions.
pub fn session_action(
    event: CheckinEvent,
    at: Timestamp,
    tz: &TimeZone,
    last: Option<LastSession<'_>>,
) -> SessionAction {
    let today = local_date(at, tz);
    let same_day = last.filter(|s| s.local_date == today);
    match event {
        CheckinEvent::Arrive | CheckinEvent::Nfc => {
            if let Some(s) = last
                && let Some(ended) = s.ended_at
                && at >= ended
                && at.duration_since(ended) <= REOPEN_WINDOW
            {
                return SessionAction::Reopen(s.id.to_owned());
            }
            match same_day {
                Some(s) if s.ended_at.is_none() => SessionAction::Noop,
                _ => SessionAction::Create {
                    local_date: today,
                    started_at: Some(at),
                    ended_at: None,
                },
            }
        }
        CheckinEvent::Leave => match same_day {
            // Open: close it. Closed: duplicate Leave, move ended_at.
            Some(s) => SessionAction::Close(s.id.to_owned()),
            // Missed Arrive: record attendance anyway, already closed.
            None => SessionAction::Create {
                local_date: today,
                started_at: None,
                ended_at: Some(at),
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn la_tz() -> TimeZone {
        TimeZone::get("America/Los_Angeles").unwrap()
    }

    /// (id, local_date, started_at, ended_at)
    type Row = (String, Date, Option<Timestamp>, Option<Timestamp>);

    /// A tiny in-memory store that applies actions, for event-sequence tests.
    #[derive(Default)]
    struct Store {
        rows: Vec<Row>,
    }

    impl Store {
        fn last(&self) -> Option<LastSession<'_>> {
            self.rows.last().map(|(id, d, _, e)| LastSession {
                id,
                local_date: *d,
                ended_at: *e,
            })
        }
        fn apply(&mut self, event: CheckinEvent, at: Timestamp) -> SessionAction {
            let a = session_action(event, at, &la_tz(), self.last());
            match &a {
                SessionAction::Create {
                    local_date,
                    started_at,
                    ended_at,
                } => {
                    let id = format!("s{}", self.rows.len() + 1);
                    self.rows.push((id, *local_date, *started_at, *ended_at));
                }
                SessionAction::Reopen(id) => self.row(id).3 = None,
                SessionAction::Close(id) => self.row(id).3 = Some(at),
                SessionAction::Noop => {}
            }
            a
        }
        fn row(&mut self, id: &str) -> &mut Row {
            self.rows.iter_mut().find(|r| r.0 == id).unwrap()
        }
    }

    /// Local wall time in Los Angeles, as UTC.
    fn la(y: i16, m: i8, d: i8, h: i8, min: i8) -> Timestamp {
        la_tz()
            .to_timestamp(jiff::civil::date(y, m, d).at(h, min, 0, 0))
            .unwrap()
    }

    fn date(y: i16, m: i8, d: i8) -> Date {
        jiff::civil::date(y, m, d)
    }

    use CheckinEvent::*;

    #[test]
    fn local_date_uses_timezone() {
        // 2026-03-11 02:00 UTC is still March 10 in LA.
        let at: Timestamp = "2026-03-11T02:00:00Z".parse().unwrap();
        assert_eq!(local_date(at, &la_tz()), date(2026, 3, 10));
        assert_eq!(local_date(at, &TimeZone::UTC), date(2026, 3, 11));
        assert_eq!(
            local_date(at, &TimeZone::get("Asia/Tokyo").unwrap()),
            date(2026, 3, 11)
        );
    }

    #[test]
    fn normal_class() {
        let mut s = Store::default();
        let arrive = la(2026, 3, 10, 18, 0);
        assert_eq!(
            s.apply(Arrive, arrive),
            SessionAction::Create {
                local_date: date(2026, 3, 10),
                started_at: Some(arrive),
                ended_at: None
            }
        );
        assert_eq!(
            s.apply(Leave, la(2026, 3, 10, 19, 30)),
            SessionAction::Close("s1".into())
        );
        assert_eq!(s.rows.len(), 1);
        assert_eq!(s.rows[0].3, Some(la(2026, 3, 10, 19, 30)));
    }

    #[test]
    fn stepping_out_between_classes() {
        let mut s = Store::default();
        s.apply(Arrive, la(2026, 3, 10, 18, 0));
        s.apply(Leave, la(2026, 3, 10, 19, 0));
        assert_eq!(
            s.apply(Arrive, la(2026, 3, 10, 19, 20)),
            SessionAction::Reopen("s1".into())
        );
        assert_eq!(s.rows[0].3, None);
        assert_eq!(
            s.apply(Leave, la(2026, 3, 10, 20, 30)),
            SessionAction::Close("s1".into())
        );
        assert_eq!(s.rows.len(), 1);
        assert_eq!(s.rows[0].3, Some(la(2026, 3, 10, 20, 30)));
    }

    #[test]
    fn nfc_reopens_and_window_edge() {
        let mut s = Store::default();
        s.apply(Arrive, la(2026, 3, 10, 18, 0));
        s.apply(Leave, la(2026, 3, 10, 19, 0));
        assert_eq!(
            s.apply(Nfc, la(2026, 3, 10, 19, 30)),
            SessionAction::Reopen("s1".into())
        );
        s.apply(Leave, la(2026, 3, 10, 20, 0));
        // 31 minutes later: a new session.
        assert!(matches!(
            s.apply(Arrive, la(2026, 3, 10, 20, 31)),
            SessionAction::Create { .. }
        ));
        assert_eq!(s.rows.len(), 2);
    }

    #[test]
    fn missed_arrive() {
        let mut s = Store::default();
        let leave = la(2026, 3, 10, 19, 30);
        assert_eq!(
            s.apply(Leave, leave),
            SessionAction::Create {
                local_date: date(2026, 3, 10),
                started_at: None,
                ended_at: Some(leave)
            }
        );
        // An open session from an earlier day doesn't absorb today's Leave.
        let mut s = Store::default();
        s.apply(Arrive, la(2026, 3, 9, 18, 0));
        assert!(matches!(
            s.apply(Leave, la(2026, 3, 10, 19, 30)),
            SessionAction::Create {
                started_at: None,
                ended_at: Some(_),
                ..
            }
        ));
    }

    #[test]
    fn duplicate_arrive() {
        let mut s = Store::default();
        s.apply(Arrive, la(2026, 3, 10, 18, 0));
        assert_eq!(s.apply(Arrive, la(2026, 3, 10, 18, 5)), SessionAction::Noop);
        assert_eq!(s.apply(Nfc, la(2026, 3, 10, 18, 6)), SessionAction::Noop);
        assert_eq!(s.rows.len(), 1);
    }

    #[test]
    fn arrive_with_open_session_from_earlier_day_creates() {
        let mut s = Store::default();
        s.apply(Arrive, la(2026, 3, 9, 18, 0));
        assert!(matches!(
            s.apply(Arrive, la(2026, 3, 10, 18, 0)),
            SessionAction::Create { .. }
        ));
        assert_eq!(s.rows.len(), 2);
    }

    #[test]
    fn duplicate_leave_moves_ended_at() {
        let mut s = Store::default();
        s.apply(Arrive, la(2026, 3, 10, 18, 0));
        s.apply(Leave, la(2026, 3, 10, 19, 30));
        assert_eq!(
            s.apply(Leave, la(2026, 3, 10, 19, 45)),
            SessionAction::Close("s1".into())
        );
        assert_eq!(s.rows.len(), 1);
        assert_eq!(s.rows[0].3, Some(la(2026, 3, 10, 19, 45)));
    }

    #[test]
    fn class_crossing_midnight_utc() {
        // 16:30–18:30 PDT is 23:30–01:30 UTC: one session, one local date.
        let mut s = Store::default();
        let arrive = la(2026, 6, 10, 16, 30);
        let leave = la(2026, 6, 10, 18, 30);
        assert_ne!(
            local_date(arrive, &TimeZone::UTC),
            local_date(leave, &TimeZone::UTC)
        );
        s.apply(Arrive, arrive);
        assert_eq!(s.apply(Leave, leave), SessionAction::Close("s1".into()));
        assert_eq!(s.rows.len(), 1);
        assert_eq!(s.rows[0].1, date(2026, 6, 10));
    }

    #[test]
    fn source_mapping() {
        assert_eq!(Arrive.source(), Source::Arrive);
        assert_eq!(Leave.source(), Source::Leave);
        assert_eq!(Nfc.source(), Source::Nfc);
    }
}
