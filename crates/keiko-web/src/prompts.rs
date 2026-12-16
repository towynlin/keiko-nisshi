//! The question asked for each recent session, from `GET /api/prompts`, cached
//! in `localStorage` so the write page shows it offline. Fetched on app load
//! and after a sync (at most every 30 s).

use keiko_core::{QUESTIONS, Question, SessionType, pick_question};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::api::{self, Prompt};
use crate::store::{SyncState, use_store};

const KEY: &str = "keiko.prompts";
const MIN_GAP_MS: f64 = 30_000.0;
/// How many recent questions a local pick avoids (as the server does).
const RECENT: usize = 5;

/// Handle in context.
#[derive(Clone, Copy)]
pub struct Prompts {
    /// Newest first.
    list: RwSignal<Vec<Prompt>>,
    last_fetch: StoredValue<f64>,
}

pub fn use_prompts() -> Prompts {
    expect_context()
}

fn storage() -> Option<web_sys::Storage> {
    window().local_storage().ok().flatten()
}

/// The pool question with this key.
pub fn question(key: &str) -> Option<&'static Question> {
    QUESTIONS.iter().find(|q| q.key == key)
}

impl Prompts {
    /// Needs the store in context.
    pub fn provide() {
        let cached = storage()
            .and_then(|s| s.get_item(KEY).ok().flatten())
            .and_then(|j| serde_json::from_str(&j).ok())
            .unwrap_or_default();
        let p = Prompts {
            list: RwSignal::new(cached),
            last_fetch: StoredValue::new(f64::NEG_INFINITY),
        };
        provide_context(p);
        let store = use_store();
        Effect::new(move |_| {
            if store.state() == SyncState::Idle {
                p.fetch();
            }
        });
    }

    fn fetch(self) {
        let now = js_sys::Date::now();
        if now - self.last_fetch.get_value() < MIN_GAP_MS {
            return;
        }
        self.last_fetch.set_value(now);
        spawn_local(async move {
            match api::prompts().await {
                Ok(list) => self.set(list),
                Err(e) => leptos::logging::warn!("prompts: {e}"),
            }
        });
    }

    fn set(self, list: Vec<Prompt>) {
        if let (Some(s), Ok(j)) = (storage(), serde_json::to_string(&list)) {
            _ = s.set_item(KEY, &j);
        }
        self.list.set(list);
    }

    /// Untracked: the cached question for this session.
    pub fn get(&self, session_id: &str) -> Option<&'static Question> {
        self.list.with_untracked(|l| {
            l.iter()
                .find(|p| p.session_id == session_id)
                .and_then(|p| question(&p.prompt_key))
        })
    }

    /// Record a question the server asked for this session.
    pub fn remember(&self, session_id: &str, key: &str) {
        let mut list = self.list.get_untracked();
        list.retain(|p| p.session_id != session_id);
        list.insert(
            0,
            Prompt {
                session_id: session_id.to_owned(),
                prompt_key: key.to_owned(),
            },
        );
        self.set(list);
    }

    /// Offline, with nothing cached: pick as the server would, avoiding the
    /// last questions this device knows of.
    pub fn pick(&self, session_type: SessionType) -> &'static Question {
        self.list.with_untracked(|l| {
            let recent: Vec<&str> = l
                .iter()
                .take(RECENT)
                .map(|p| p.prompt_key.as_str())
                .collect();
            pick_question(session_type, &recent)
        })
    }
}
