//! Push toggle (P3 CS13b): the DOM and service-worker glue. The state machine and the subscription validation are in
//! `logic` and tested natively. Permission is requested only after a click. The VAPID public key comes from the
//! server route and is never logged. DOM parts only compile for wasm32; they were not executed.

use dirigent_protocol::api::{PushSubscriptionResponse, PushSubscriptionsResponse, VapidKeyResponse};
use dirigent_protocol::routes;
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::js_sys::{Reflect, Uint8Array};

use super::logic::{
    PermissionAnswer, PushAction, PushState, after_permission, after_subscribe, decode_base64url,
    encode_query, toggle_action, validate_subscription,
};
use super::subscription::{id_for_endpoint, restore};
use crate::api::post;
use crate::app::Ctx;

/// Reads the browser's current notification permission. `Unsupported` when the Notification API is absent.
#[must_use]
pub fn current_permission() -> PushState {
    let Some(window) = web_sys::window() else { return PushState::Unsupported };
    if !Reflect::has(&window, &"Notification".into()).unwrap_or(false) {
        return PushState::Unsupported;
    }
    match web_sys::Notification::permission() {
        web_sys::NotificationPermission::Granted => PushState::Granted,
        web_sys::NotificationPermission::Denied => PushState::Denied,
        _ => PushState::Default,
    }
}

/// Maps the browser's permission answer text to the pure answer. Anything but `granted` or `denied` is dismissed.
fn answer_of(text: &str) -> PermissionAnswer {
    match text {
        "granted" => PermissionAnswer::Granted,
        "denied" => PermissionAnswer::Denied,
        _ => PermissionAnswer::Dismissed,
    }
}

/// Runs the action of the toggle and writes the resulting state. `sub_id` holds the server id of the subscription.
pub fn run(ctx: Ctx, state: RwSignal<PushState>, sub_id: RwSignal<Option<String>>) {
    match toggle_action(state.get_untracked()) {
        PushAction::None => {}
        PushAction::RequestPermission => spawn_local(async move {
            let Ok(promise) = web_sys::Notification::request_permission() else { return };
            let text = JsFuture::from(promise).await.ok().and_then(|v| v.as_string()).unwrap_or_default();
            state.set(after_permission(answer_of(&text)));
        }),
        PushAction::Subscribe => spawn_local(async move {
            match subscribe(ctx).await {
                Ok(id) => {
                    sub_id.set(Some(id));
                    state.set(after_subscribe(true));
                }
                Err(()) => state.set(after_subscribe(false)),
            }
        }),
        PushAction::Unsubscribe => spawn_local(async move {
            // After a reload the id is not in memory: it is found by this browser's endpoint in the server's list.
            let id = match sub_id.get_untracked() {
                Some(id) => Some(id),
                None => server_id_of_this_browser().await,
            };
            if let Some(id) = id {
                let path = routes::PUSH_SUBSCRIPTION.replace("{id}", &encode_query(&id));
                let csrf = ctx.csrf.get_untracked();
                let _ = delete_empty(&path, csrf.as_str()).await;
            }
            sub_id.set(None);
            state.set(PushState::Granted);
        }),
    }
}

/// Fetches the VAPID public key, subscribes through the service worker and registers the subscription. Returns the
/// server subscription id, or `Err(())` on any failure. No key or endpoint text is logged.
async fn subscribe(ctx: Ctx) -> Result<String, ()> {
    let key: VapidKeyResponse = get_json(routes::PUSH_VAPID_PUBLIC_KEY).await?;
    let key_bytes = decode_base64url(&key.public_key).ok_or(())?;
    let window = web_sys::window().ok_or(())?;
    let container = window.navigator().service_worker();
    let ready = JsFuture::from(container.ready().map_err(|_| ())?).await.map_err(|_| ())?;
    let registration: web_sys::ServiceWorkerRegistration = ready.dyn_into().map_err(|_| ())?;
    let manager = registration.push_manager().map_err(|_| ())?;
    let options = web_sys::PushSubscriptionOptionsInit::new();
    options.set_user_visible_only(true);
    let key_array = Uint8Array::from(key_bytes.as_slice());
    options.set_application_server_key(&key_array.into());
    let subscribed =
        JsFuture::from(manager.subscribe_with_options(&options).map_err(|_| ())?).await.map_err(|_| ())?;
    let sub: web_sys::PushSubscription = subscribed.dyn_into().map_err(|_| ())?;
    let json = web_sys::PushSubscription::to_json(&sub).map_err(|_| ())?;
    let keys = Reflect::get(&json, &"keys".into()).map_err(|_| ())?;
    let p256dh = Reflect::get(&keys, &"p256dh".into()).map_err(|_| ())?.as_string().ok_or(())?;
    let auth = Reflect::get(&keys, &"auth".into()).map_err(|_| ())?.as_string().ok_or(())?;
    let body = validate_subscription(&sub.endpoint(), &p256dh, &auth).map_err(|_| ())?;
    let csrf = ctx.csrf.get_untracked();
    let stored: PushSubscriptionResponse =
        post(routes::PUSH_SUBSCRIPTIONS, Some(csrf.as_str()), &body).await.map_err(|_| ())?;
    Ok(stored.id)
}

/// GET of a JSON route with cookies. Errors carry no body text.
pub(super) async fn get_json<T: serde::de::DeserializeOwned>(path: &str) -> Result<T, ()> {
    let response = gloo_net::http::Request::get(path)
        .credentials(web_sys::RequestCredentials::Include)
        .send()
        .await
        .map_err(|_| ())?;
    if !response.ok() {
        return Err(());
    }
    response.json::<T>().await.map_err(|_| ())
}

/// The endpoint of this browser's push subscription, if the browser holds one. Errors and "no subscription" are `None`.
async fn browser_endpoint() -> Option<String> {
    let window = web_sys::window()?;
    let container = window.navigator().service_worker();
    let ready = JsFuture::from(container.ready().ok()?).await.ok()?;
    let registration: web_sys::ServiceWorkerRegistration = ready.dyn_into().ok()?;
    let manager = registration.push_manager().ok()?;
    let found = JsFuture::from(manager.get_subscription().ok()?).await.ok()?;
    let sub: web_sys::PushSubscription = found.dyn_into().ok()?;
    Some(sub.endpoint())
}

/// The server id of this browser's subscription: its endpoint looked up in the server's list.
async fn server_id_of_this_browser() -> Option<String> {
    let endpoint = browser_endpoint().await?;
    let list: PushSubscriptionsResponse = get_json(routes::PUSH_SUBSCRIPTIONS).await.ok()?;
    id_for_endpoint(&list.subscriptions, &endpoint)
}

/// DELETE with cookies and the CSRF header. Errors carry no body text.
async fn delete_empty(path: &str, csrf: &str) -> Result<(), ()> {
    let response = gloo_net::http::Request::delete(path)
        .credentials(web_sys::RequestCredentials::Include)
        .header(dirigent_protocol::CSRF_HEADER, csrf)
        .send()
        .await
        .map_err(|_| ())?;
    if response.ok() { Ok(()) } else { Err(()) }
}

/// The push toggle. The label and the state are text; a denied state does nothing on click.
#[component]
pub fn PushToggle(ctx: Ctx) -> impl IntoView {
    let state = RwSignal::new(current_permission());
    let sub_id = RwSignal::new(None::<String>);
    // After a reload the toggle is `Subscribed` only when this browser's endpoint is in the server's list.
    spawn_local(async move {
        let permission = state.get_untracked();
        let endpoint = browser_endpoint().await;
        let list = match get_json::<PushSubscriptionsResponse>(routes::PUSH_SUBSCRIPTIONS).await {
            Ok(body) => body.subscriptions,
            Err(()) => Vec::new(),
        };
        let restored = restore(permission, endpoint.as_deref(), &list);
        sub_id.set(restored.id);
        state.set(restored.state);
    });
    let label = move || match state.get() {
        PushState::Unsupported => "Notifications are not supported in this browser.",
        PushState::Default => "Turn on notifications",
        PushState::Granted => "Finish turning on notifications",
        PushState::Denied => "Notifications are blocked in the browser settings.",
        PushState::Subscribed => "Turn off notifications",
    };
    view! {
        <div class="push-toggle">
            <button type="button" disabled=move || state.get() == PushState::Unsupported
                on:click=move |_| run(ctx, state, sub_id)>
                {label}
            </button>
        </div>
    }
}
