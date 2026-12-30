//! `/app/settings/notifications`: turn the after-class reminder on or off for this device.

use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::{api, push};

#[component]
pub fn Notifications() -> impl IntoView {
    // None while checking.
    let on = RwSignal::new(None::<bool>);
    let busy = RwSignal::new(false);
    let status = RwSignal::new(None::<(bool, String)>);
    let fail = move |e: String| status.set(Some((false, e)));

    if push::supported() {
        spawn_local(async move {
            match push::refresh().await {
                Ok(v) => on.set(Some(v)),
                Err(e) => {
                    on.set(Some(false));
                    fail(e);
                }
            }
        });
    }

    let enable = move |_| {
        status.set(None);
        let permission = match push::ask() {
            Ok(p) => p,
            Err(e) => return fail(e),
        };
        busy.set(true);
        spawn_local(async move {
            match push::enable(permission).await {
                Ok(()) => on.set(Some(true)),
                Err(e) => fail(e),
            }
            busy.set(false);
        });
    };
    let disable = move |_| {
        status.set(None);
        busy.set(true);
        spawn_local(async move {
            match push::disable().await {
                Ok(()) => on.set(Some(false)),
                Err(e) => fail(e),
            }
            busy.set(false);
        });
    };
    let test = move |_| {
        status.set(None);
        busy.set(true);
        spawn_local(async move {
            match api::push_test().await {
                Ok(t) if t.sent == t.total => status.set(Some((true, "Sent.".into()))),
                Ok(t) => fail(format!("Sent to {} of {} devices.", t.sent, t.total)),
                Err(e) => fail(e),
            }
            busy.set(false);
        });
    };

    let controls = move || {
        if !push::supported() {
            return view! {
                <p class="warn">"This browser can't receive notifications. On iPhone, add Keiko to the Home Screen (Share → Add to Home Screen) and open it from there."</p>
            }
            .into_any();
        }
        match on.get() {
            None => view! { <p class="meta">"Checking…"</p> }.into_any(),
            Some(true) => view! {
                <p>"On for this device."</p>
                <p>
                    <button type="button" disabled=busy on:click=test>"Send a test"</button> " "
                    <button type="button" class="link" disabled=busy on:click=disable>"Turn off"</button>
                </p>
            }
            .into_any(),
            Some(false) if push::denied() => view! {
                <p class="warn">"Notifications are blocked. Allow them for Keiko in the system settings, then come back."</p>
            }
            .into_any(),
            Some(false) => view! {
                <p><button type="button" disabled=busy on:click=enable>"Turn on"</button></p>
            }
            .into_any(),
        }
    };

    view! {
        <header class="band"><h1>"Notifications"</h1></header>
        <div class="page">
        <p>"One reminder, 30 minutes after you leave the dōjō. None if you've already written."</p>
        {controls}
        {move || status.get().map(|(ok, m)| view! {
            <p class=if ok { "" } else { "warn" }>{m}</p>
        })}
        </div>
    }
}
