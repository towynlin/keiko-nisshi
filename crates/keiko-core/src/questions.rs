//! Reflection question pool (DESIGN §2, §4). One question per prompt.

use core::cmp::Reverse;

use crate::SessionType;

/// A reflection question. `key` is stored as `entries.prompt_key` and never changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Question {
    pub key: &'static str,
    pub session_type: SessionType,
    pub text: &'static str,
    /// Kept so old entries still show their question; never picked.
    pub retired: bool,
}

const fn q(key: &'static str, session_type: SessionType, text: &'static str) -> Question {
    Question {
        key,
        session_type,
        text,
        retired: false,
    }
}

const fn retired(key: &'static str, session_type: SessionType, text: &'static str) -> Question {
    Question {
        retired: true,
        ..q(key, session_type, text)
    }
}

/// The static pool, in pick order. Keys are ASCII and stable: never rename or
/// remove one; retire it instead.
pub const QUESTIONS: &[Question] = &[
    q(
        "class-how-did-it-go",
        SessionType::Class,
        "How did class go?",
    ),
    // Duplicated the write page's fixed intention field.
    retired(
        "class-one-thing",
        SessionType::Class,
        "What's one thing to work on next time?",
    ),
    q("class-clicked", SessionType::Class, "What clicked today?"),
    q(
        "class-stuck",
        SessionType::Class,
        "Where did you get stuck?",
    ),
    q(
        "class-sensei-said",
        SessionType::Class,
        "What did sensei say that stayed with you?",
    ),
    q(
        "class-partner",
        SessionType::Class,
        "What did you learn from a partner today?",
    ),
    q(
        "class-body",
        SessionType::Class,
        "Where did you feel tension in your body?",
    ),
    q(
        "seminar-instructor-diff",
        SessionType::Seminar,
        "What did the instructor do differently from your sensei?",
    ),
    q(
        "seminar-take-home",
        SessionType::Seminar,
        "What will you take home to your dōjō?",
    ),
    q(
        "seminar-surprise",
        SessionType::Seminar,
        "What surprised you?",
    ),
    q(
        "visit-dojo-diff",
        SessionType::Visit,
        "What's different about how this dōjō trains?",
    ),
    q(
        "visit-borrow",
        SessionType::Visit,
        "What would you borrow from this dōjō?",
    ),
];

/// Pick a question for `session_type`. `recent_keys` lists used keys, most recent
/// first. Returns the first question in pool order whose key isn't in
/// `recent_keys`; if all are used, the one whose latest use is oldest.
pub fn pick_question(session_type: SessionType, recent_keys: &[&str]) -> &'static Question {
    let last_use = |key: &str| recent_keys.iter().position(|k| *k == key);
    QUESTIONS
        .iter()
        .filter(|q| q.session_type == session_type && !q.retired)
        // Never used first (pool order), then larger index = older use.
        .min_by_key(|q| match last_use(q.key) {
            None => (false, Reverse(0)),
            Some(i) => (true, Reverse(i)),
        })
        .expect("every session type has questions")
}

#[cfg(test)]
mod tests {
    use super::*;
    use SessionType::*;
    use std::collections::BTreeSet;

    fn keys(t: SessionType) -> Vec<&'static str> {
        QUESTIONS
            .iter()
            .filter(|q| q.session_type == t && !q.retired)
            .map(|q| q.key)
            .collect()
    }

    #[test]
    fn pool_shape() {
        assert!(keys(Class).len() >= 5);
        assert!(keys(Seminar).len() >= 2);
        assert!(keys(Visit).len() >= 2);
        let unique: BTreeSet<_> = QUESTIONS.iter().map(|q| q.key).collect();
        assert_eq!(unique.len(), QUESTIONS.len());
        for q in QUESTIONS {
            assert!(
                q.key.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'),
                "{}",
                q.key
            );
        }
    }

    #[test]
    fn never_picks_retired() {
        let mut recent: Vec<&str> = Vec::new();
        for _ in 0..2 * QUESTIONS.len() {
            let q = pick_question(Class, &recent);
            assert!(!q.retired, "{}", q.key);
            recent.insert(0, q.key);
        }
    }

    #[test]
    fn picks_matching_type() {
        for t in SessionType::ALL {
            assert_eq!(pick_question(*t, &[]).session_type, *t);
        }
    }

    #[test]
    fn skips_recent() {
        let first = pick_question(Class, &[]).key;
        let second = pick_question(Class, &[first]).key;
        assert_ne!(first, second);
        assert_eq!(second, keys(Class)[1]);
    }

    #[test]
    fn rotates_through_pool_then_least_recent() {
        let mut recent: Vec<&str> = Vec::new();
        let n = keys(Class).len();
        for _ in 0..n {
            let k = pick_question(Class, &recent).key;
            assert!(!recent.contains(&k));
            recent.insert(0, k);
        }
        // All used: the oldest one comes back.
        assert_eq!(pick_question(Class, &recent).key, *recent.last().unwrap());
    }

    #[test]
    fn deterministic() {
        let recent = ["visit-dojo-diff", "visit-borrow", "visit-dojo-diff"];
        assert_eq!(pick_question(Visit, &recent).key, "visit-borrow");
        assert_eq!(pick_question(Visit, &recent), pick_question(Visit, &recent));
    }

    #[test]
    fn ignores_other_types_keys() {
        assert_eq!(
            pick_question(Seminar, &["class-one-thing"]).key,
            keys(Seminar)[0]
        );
    }
}
