//! This device's web push subscription (ADR 0005). `public/sw.js` shows the notifications.

use js_sys::Reflect;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    Notification, NotificationPermission, PushSubscription, PushSubscriptionOptionsInit,
    ServiceWorkerRegistration,
};

use crate::api;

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

/// Whether this device is subscribed. Registers the subscription with the server again,
/// in case the server lost it.
pub async fn refresh() -> Result<bool, String> {
    if !supported() {
        return Ok(false);
    }
    match current().await? {
        Some(sub) => api::push_subscribe(&sub.endpoint()).await.map(|()| true),
        None => Ok(false),
    }
}

/// Asks for permission. Call it directly in the click handler: iOS ignores requests made
/// any later.
pub fn ask() -> Result<js_sys::Promise, String> {
    Notification::request_permission()
        .map(JsCast::unchecked_into)
        .map_err(message)
}

/// Subscribes this device once `permission` (from [`ask`]) is granted.
pub async fn enable(permission: js_sys::Promise) -> Result<(), String> {
    let answer = JsFuture::from(permission).await.map_err(message)?;
    if answer.as_string().as_deref() != Some("granted") {
        return Err("Notifications weren't allowed.".into());
    }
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
    api::push_subscribe(&sub.endpoint()).await
}

pub async fn disable() -> Result<(), String> {
    let Some(sub) = current().await? else {
        return Ok(());
    };
    api::push_unsubscribe(&sub.endpoint()).await?;
    JsFuture::from(sub.unsubscribe().map_err(message)?)
        .await
        .map_err(message)?;
    Ok(())
}
