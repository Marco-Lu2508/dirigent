//! Bodies of the Web Push routes (P3, CS12).

use serde::{Deserialize, Serialize};

/// Body of [`crate::routes::PUSH_SUBSCRIPTIONS`] (`POST`): what the browser's `PushManager` returned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushSubscribeRequest {
    /// The push service endpoint (`https://` only; the server checks it).
    pub endpoint: String,
    /// The browser's P-256 public key, base64url.
    pub p256dh: String,
    /// The browser's auth secret, base64url.
    pub auth: String,
}

/// Response of [`crate::routes::PUSH_SUBSCRIPTIONS`] (`POST`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushSubscriptionResponse {
    /// Identifier of the stored subscription, for [`crate::routes::PUSH_SUBSCRIPTION`].
    pub id: String,
}

/// Response of [`crate::routes::PUSH_VAPID_PUBLIC_KEY`] (`GET`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VapidKeyResponse {
    /// The application server key, base64url of the uncompressed P-256 point.
    pub public_key: String,
}

/// One stored subscription as the list route shows it: its id and push endpoint. The keys are never listed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushSubscriptionSummary {
    /// Identifier, for [`crate::routes::PUSH_SUBSCRIPTION`].
    pub id: String,
    /// The push service endpoint the subscription was stored with.
    pub endpoint: String,
}

/// Response of [`crate::routes::PUSH_SUBSCRIPTIONS`] (`GET`): the subscriptions of the server, in storage order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushSubscriptionsResponse {
    /// The stored subscriptions.
    pub subscriptions: Vec<PushSubscriptionSummary>,
}
