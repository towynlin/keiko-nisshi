//! Organizations and rank requirements from `GET /api/requirements`, cached
//! in `localStorage` so progress works offline. Fetched once per app load and
//! again on `online` until a fetch succeeds.

use keiko_core::Catalog;
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::api;

const KEY: &str = "keiko.requirements";

/// Handle in context. Empty until the cache or the server answers.
#[derive(Clone, Copy)]
pub struct Requirements {
    catalog: RwSignal<Option<Catalog>>,
    fresh: RwSignal<bool>,
}

/// The requirements from context. Panics outside `App`.
pub fn use_requirements() -> Requirements {
    expect_context()
}

fn storage() -> Option<web_sys::Storage> {
    window().local_storage().ok().flatten()
}

impl Requirements {
    /// Load the cache, put the handle in context, and fetch.
    pub fn provide() {
        let cached = storage()
            .and_then(|s| s.get_item(KEY).ok().flatten())
            .and_then(|j| serde_json::from_str(&j).ok());
        let r = Requirements {
            catalog: RwSignal::new(cached),
            fresh: RwSignal::new(false),
        };
        provide_context(r);
        r.fetch();
        _ = window_event_listener(leptos::ev::online, move |_| {
            if !r.fresh.get_untracked() {
                r.fetch();
            }
        });
    }

    fn fetch(self) {
        spawn_local(async move {
            match api::requirements().await {
                Ok(c) => {
                    if let (Some(s), Ok(j)) = (storage(), serde_json::to_string(&c)) {
                        _ = s.set_item(KEY, &j);
                    }
                    self.fresh.set(true);
                    self.catalog.set(Some(c));
                }
                Err(e) => leptos::logging::warn!("requirements: {e}"),
            }
        });
    }

    /// Tracked: run `f` on the catalog, empty if not loaded.
    pub fn with<T>(&self, f: impl FnOnce(&Catalog) -> T) -> T {
        self.catalog.with(|c| match c {
            Some(c) => f(c),
            None => f(&Catalog::default()),
        })
    }

    /// Tracked. False until loaded from cache or server.
    pub fn loaded(&self) -> bool {
        self.catalog.with(Option::is_some)
    }
}
