//! Day counter (DESIGN §6, rank progress).

use std::collections::BTreeSet;

use chrono::NaiveDate;

use crate::SessionType;

/// Counts per session type.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ByType {
    pub class: u32,
    pub seminar: u32,
    pub visit: u32,
}

impl ByType {
    pub fn get(&self, t: SessionType) -> u32 {
        match t {
            SessionType::Class => self.class,
            SessionType::Seminar => self.seminar,
            SessionType::Visit => self.visit,
        }
    }

    fn bump(&mut self, t: SessionType) {
        match t {
            SessionType::Class => self.class += 1,
            SessionType::Seminar => self.seminar += 1,
            SessionType::Visit => self.visit += 1,
        }
    }
}

/// A total and its breakdown by type.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    pub total: u32,
    pub by_type: ByType,
}

/// Both count modes. `days`: `COUNT(DISTINCT local_date)`; `sessions`: `COUNT(*)`.
/// In `days.by_type` a day counts once under each type that occurs on it, so
/// the breakdown can sum to more than `days.total`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DayCount {
    pub days: Tally,
    pub sessions: Tally,
}

/// Count sessions with `local_date >= since`. Each item is (`local_date`, `type`).
pub fn count_days<I>(sessions: I, since: NaiveDate) -> DayCount
where
    I: IntoIterator<Item = (NaiveDate, SessionType)>,
{
    let mut out = DayCount::default();
    let mut days = BTreeSet::new();
    let mut day_types = BTreeSet::new();
    for (d, t) in sessions.into_iter().filter(|(d, _)| *d >= since) {
        out.sessions.total += 1;
        out.sessions.by_type.bump(t);
        if days.insert(d) {
            out.days.total += 1;
        }
        if day_types.insert((d, t)) {
            out.days.by_type.bump(t);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use SessionType::*;

    fn d(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
    }

    #[test]
    fn empty() {
        assert_eq!(count_days([], d(1)), DayCount::default());
    }

    #[test]
    fn seminar_day_counts_once_in_days_mode() {
        let rows = [
            (d(5), Class),
            (d(7), Seminar),
            (d(7), Seminar),
            (d(7), Seminar),
            (d(8), Visit),
        ];
        let c = count_days(rows, d(1));
        assert_eq!(c.days.total, 3);
        assert_eq!(
            c.days.by_type,
            ByType {
                class: 1,
                seminar: 1,
                visit: 1
            }
        );
        assert_eq!(c.sessions.total, 5);
        assert_eq!(
            c.sessions.by_type,
            ByType {
                class: 1,
                seminar: 3,
                visit: 1
            }
        );
    }

    #[test]
    fn mixed_day_counts_under_each_type() {
        let rows = [(d(7), Class), (d(7), Seminar)];
        let c = count_days(rows, d(1));
        assert_eq!(c.days.total, 1);
        assert_eq!(
            c.days.by_type,
            ByType {
                class: 1,
                seminar: 1,
                visit: 0
            }
        );
        assert_eq!(c.days.by_type.get(Seminar), 1);
    }

    #[test]
    fn since_is_inclusive() {
        let rows = [(d(4), Class), (d(5), Class), (d(6), Class)];
        let c = count_days(rows, d(5));
        assert_eq!(c.days.total, 2);
        assert_eq!(c.sessions.total, 2);
    }
}
