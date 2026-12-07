//! Web Push routes (P3, CS12). `POST` subscribes, `DELETE` unsubscribes, `GET` returns the VAPID public key.
//! Subscription bodies are [`crate::api::PushSubscribeRequest`]; the public key response is [`crate::api::VapidKeyResponse`].
//! Every route sits behind the guard, and write routes check the CSRF header like the other write routes.

/// Subscribe a browser to notifications. `POST`, body [`crate::api::PushSubscribeRequest`]. Response: 201 with the
/// stored subscription id as [`crate::api::PushSubscriptionResponse`]. `GET` lists the stored subscriptions as
/// [`crate::api::PushSubscriptionsResponse`], so a reloaded page can find the id of its own subscription.
pub const PUSH_SUBSCRIPTIONS: &str = "/api/v1/push/subscriptions";
/// Remove a subscription. `DELETE`, no body. Response: 204, or 404 when the id is unknown.
pub const PUSH_SUBSCRIPTION: &str = "/api/v1/push/subscriptions/{id}";
/// The VAPID public key the browser subscribes with. `GET`. Response: [`crate::api::VapidKeyResponse`].
pub const PUSH_VAPID_PUBLIC_KEY: &str = "/api/v1/push/vapid-public-key";
