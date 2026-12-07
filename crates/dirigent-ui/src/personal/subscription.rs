//! Push subscription across a reload (`CS13b`, `UIW1`): the pure rule that turns the browser's permission and its current
//! push `endpoint` into the toggle state, and finds the server id of that endpoint in the server's list. The DOM glue in
//! `push.rs`
//! reads the endpoint and the list and calls these functions; native-tested in `tests/push_subscription.rs`.

use dirigent_protocol::api::PushSubscriptionSummary;

use super::logic::PushState;

/// The server id of the subscription stored with `endpoint`. `None` when the server does not hold it. An empty endpoint
/// matches nothing.
#[must_use]
pub fn id_for_endpoint(subscriptions: &[PushSubscriptionSummary], endpoint: &str) -> Option<String> {
    if endpoint.is_empty() {
        return None;
    }
    subscriptions.iter().find(|sub| sub.endpoint == endpoint).map(|sub| sub.id.clone())
}

/// The toggle state after a reload, and the server id of the subscription when there is one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restored {
    /// The state the toggle shows.
    pub state: PushState,
    /// The server id of this browser's subscription, when the toggle is `Subscribed`.
    pub id: Option<String>,
}

/// The state after a reload. Only permission `Granted` can be `Subscribed`, and only when the browser holds a push
/// subscription (`endpoint`) and the server lists it. Anything else keeps the permission state with no id, so a click
/// subscribes again instead of removing a subscription that does not exist.
#[must_use]
pub fn restore(
    permission: PushState,
    endpoint: Option<&str>,
    subscriptions: &[PushSubscriptionSummary],
) -> Restored {
    let unchanged = Restored { state: permission, id: None };
    if permission != PushState::Granted {
        return unchanged;
    }
    let Some(endpoint) = endpoint else { return unchanged };
    match id_for_endpoint(subscriptions, endpoint) {
        Some(id) => Restored { state: PushState::Subscribed, id: Some(id) },
        None => unchanged,
    }
}
