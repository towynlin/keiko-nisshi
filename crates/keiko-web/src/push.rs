//! This device's web push subscription (ADR 0005). `public/sw.js` shows the notifications.

use std::cell::RefCell;

use js_sys::{Promise, Reflect, Uint8Array};
use leptos::prelude::window_event_listener;
use leptos::task::spawn_local;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, future_to_promise};
use web_sys::{
    Notification, NotificationPermission, PushSubscription, PushSubscriptionOptionsInit,
    ServiceWorkerRegistration,
};

use crate::api;

/// `localStorage` key, present while the user wants notifications on this device. Tells
/// a subscription the browser dropped from one the user turned off.
const WANTED: &str = "keiko-push-wanted";

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

fn wanted() -> bool {
    storage().is_some_and(|s| matches!(s.get_item(WANTED), Ok(Some(_))))
}

fn set_wanted(on: bool) {
    if let Some(s) = storage() {
        let _ = if on {
            s.set_item(WANTED, "1")
        } else {
            s.remove_item(WANTED)
        };
    }
}

/// iOS has these only in an app added to the Home Screen.
pub fn supported() -> bool {
    let Some(w) = web_sys::window() else {
        return false;
    };
    let has = |o: &JsValue, k: &str| Reflect::has(o, &k.into()).unwrap_or(false);
    has(&w, "PushManager") && has(&w, "Notification") && has(&w.navigator(), "serviceWorker")
}

/// The user blocked notifications; only system settings can undo that.
pub fn denied() -> bool {
    supported() && Notification::permission() == NotificationPermission::Denied
}

fn message(e: JsValue) -> String {
    e.dyn_ref::<js_sys::Error>()
        .map_or_else(|| format!("{e:?}"), |e| String::from(e.message()))
}

async fn registration() -> Result<ServiceWorkerRegistration, String> {
    let ready = web_sys::window()
        .ok_or("no window")?
        .navigator()
        .service_worker()
        .ready()
        .map_err(message)?;
    JsFuture::from(ready)
        .await
        .map_err(message)?
        .dyn_into()
        .map_err(message)
}

async fn current() -> Result<Option<PushSubscription>, String> {
    let manager = registration().await?.push_manager().map_err(message)?;
    let sub = JsFuture::from(manager.get_subscription().map_err(message)?)
        .await
        .map_err(message)?;
    Ok(sub.dyn_into().ok())
}

/// Keeps the server's copy of the subscription current: on app load, and on `online`.
/// Failures are ignored; the next load tries again.
pub fn keep_registered() {
    let run = || {
        spawn_local(async {
            let _ = refresh().await;
        })
    };
    run();
    _ = window_event_listener(leptos::ev::online, move |_| run());
}

/// Whether `sub` was made with the server's `key`; if not, no push reaches it. True if
/// the browser doesn't say.
fn made_with(sub: &PushSubscription, key: &str) -> bool {
    let Ok(Some(buffer)) = sub.options().application_server_key() else {
        return true;
    };
    // `atob` takes standard base64, and gives one char per byte.
    let Some(Ok(key)) = web_sys::window().map(|w| w.atob(&key.replace('-', "+").replace('_', "/")))
    else {
        return true;
    };
    let bytes = Uint8Array::new(&buffer).to_vec();
    key.chars()
        .map(u32::from)
        .eq(bytes.into_iter().map(u32::from))
}

thread_local! {
    /// The `refresh` in progress. Callers share it: two at once could undo each other's
    /// new subscription.
    static REFRESH: RefCell<Option<Promise>> = const { RefCell::new(None) };
}

/// Whether this device is subscribed. Registers the subscription with the server again,
/// in case the browser replaced it or the server lost it. Subscribes again if the browser
/// dropped it or the server's key changed.
pub async fn refresh() -> Result<bool, String> {
    let promise = REFRESH.with_borrow_mut(|r| {
        r.get_or_insert_with(|| {
            future_to_promise(async {
                let result = refresh_now().await;
                REFRESH.take();
                result.map(JsValue::from).map_err(JsValue::from)
            })
        })
        .clone()
    });
    JsFuture::from(promise)
        .await
        .map(|on| on.is_truthy())
        .map_err(|e| e.as_string().unwrap_or_else(|| message(e)))
}

async fn refresh_now() -> Result<bool, String> {
    if !supported() {
        return Ok(false);
    }
    match current().await? {
        Some(sub) => {
            set_wanted(true);
            if made_with(&sub, &api::push_key().await?) {
                api::push_subscribe(&sub.endpoint()).await?;
            } else {
                remove(&sub).await?;
                subscribe().await?;
            }
            Ok(true)
        }
        None if wanted() && Notification::permission() == NotificationPermission::Granted => {
            subscribe().await.map(|()| true)
        }
        None => Ok(false),
    }
}

/// Asks for permission. Call it directly in the click handler: iOS ignores requests made
/// any later.
pub fn ask() -> Result<Promise, String> {
    Notification::request_permission()
        .map(JsCast::unchecked_into)
        .map_err(message)
}

/// Subscribes this device once `permission` (from [`ask`]) is granted.
pub async fn enable(permission: Promise) -> Result<(), String> {
    let answer = JsFuture::from(permission).await.map_err(message)?;
    if answer.as_string().as_deref() != Some("granted") {
        return Err("Notifications weren't allowed.".into());
    }
    subscribe().await
}

/// Needs permission.
async fn subscribe() -> Result<(), String> {
    let key = api::push_key().await?;
    let options = PushSubscriptionOptionsInit::new();
    options.set_user_visible_only(true);
    options.set_application_server_key(&key.into());
    let manager = registration().await?.push_manager().map_err(message)?;
    let sub: PushSubscription =
        JsFuture::from(manager.subscribe_with_options(&options).map_err(message)?)
            .await
            .map_err(message)?
            .dyn_into()
            .map_err(message)?;
    set_wanted(true);
    api::push_subscribe(&sub.endpoint()).await
}

pub async fn disable() -> Result<(), String> {
    let Some(sub) = current().await? else {
        set_wanted(false);
        return Ok(());
    };
    remove(&sub).await?;
    set_wanted(false);
    Ok(())
}

async fn remove(sub: &PushSubscription) -> Result<(), String> {
    api::push_unsubscribe(&sub.endpoint()).await?;
    JsFuture::from(sub.unsubscribe().map_err(message)?)
        .await
        .map_err(message)?;
    Ok(())
}
