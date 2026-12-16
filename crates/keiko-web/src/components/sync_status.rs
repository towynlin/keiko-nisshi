//! Header line: unsynced count, sync state, parked failures, sign-in link.

use leptos::prelude::*;

use crate::store::{SyncState, use_store};

#[component]
pub fn SyncStatus() -> impl IntoView {
    let store = use_store();
    let summary = move || {
        let n = store.pending();
        let unsynced = format!("{n} unsynced");
        match store.state() {
            SyncState::Loading => "Loading…".to_owned(),
            SyncState::Syncing if n > 0 => format!("Syncing {n}…"),
            SyncState::Syncing => "Syncing…".to_owned(),
            SyncState::Idle if n == 0 => "Synced".to_owned(),
            SyncState::Idle => unsynced,
            SyncState::Offline => format!("Offline · {unsynced}"),
            SyncState::SignedOut => format!("Signed out · {unsynced}, kept on this device."),
            SyncState::Error(e) => format!("Sync error: {e} · {unsynced}"),
        }
    };
    let signed_out = move || store.state() == SyncState::SignedOut;
    let retryable = move || matches!(store.state(), SyncState::Offline | SyncState::Error(_));
    let failed = Memo::new(move |_| store.failed());
    view! {
        <div class="sync" aria-live="polite">
            <span>{summary}</span>
            <Show when=signed_out>
                " " <a href="/login" rel="external">"Sign in"</a>
            </Show>
            <Show when=retryable>
                " " <button class="link" on:click=move |_| store.sync_now()>"Retry"</button>
            </Show>
            {move || store.storage_error().map(|e| view! {
                <p class="warn">"Device storage error: " {e}</p>
            })}
            <Show when=move || !failed.with(Vec::is_empty)>
                <details class="warn">
                    <summary>{move || format!("{} rejected by the server", failed.with(Vec::len))}</summary>
                    <ul>
                        {move || failed.get().into_iter().map(|p| view! {
                            <li>
                                {p.change.table().as_str()} " " {p.change.id().to_owned()} ": "
                                {p.failed.unwrap_or_default()}
                            </li>
                        }).collect_view()}
                    </ul>
                    <button class="link" on:click=move |_| store.retry_failed()>"Retry these"</button>
                </details>
            </Show>
        </div>
    }
}
