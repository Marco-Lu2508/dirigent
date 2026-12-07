//! Web Push routes (P3, CS12): subscribe, unsubscribe and the VAPID public key. The guard middleware checks the pairing
//! and the Origin; every mutating handler here also checks the CSRF header, as the canvas routes do. Store and notifier
//! errors map to fixed messages; no store text, endpoint or key material reaches a response.

use axum::extract::{Extension, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Json, Router};
use dirigent_protocol::api::{
    PushSubscribeRequest, PushSubscriptionResponse, PushSubscriptionSummary, PushSubscriptionsResponse,
    VapidKeyResponse,
};
use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_sched::SchedError;
use dirigent_store::AuthSession;

use crate::app::AppState;
use crate::auth::constant_time_eq;

/// An error response: a status and a fixed code and message.
struct PushHttpError {
    status: StatusCode,
    code: &'static str,
    message: &'static str,
}

impl IntoResponse for PushHttpError {
    fn into_response(self) -> Response {
        let body = serde_json::json!({ "error": { "code": self.code, "message": self.message } });
        (self.status, Json(body)).into_response()
    }
}

fn err(status: StatusCode, code: &'static str, message: &'static str) -> PushHttpError {
    PushHttpError { status, code, message }
}

/// The answer when the notifier did not open at start-up.
fn push_disabled() -> PushHttpError {
    err(StatusCode::SERVICE_UNAVAILABLE, "push_unavailable", "push notifications are not available")
}

/// Maps a scheduler error to a response without its text: an unsafe endpoint is a 400, anything else is a 500.
fn from_sched(error: SchedError) -> PushHttpError {
    match error {
        SchedError::UnsafeEndpoint(_) => {
            err(StatusCode::BAD_REQUEST, "unsafe_endpoint", "push endpoint is not allowed")
        }
        other => {
            tracing::error!(error = %other, "push subscription failed");
            err(StatusCode::INTERNAL_SERVER_ERROR, "internal", "internal error")
        }
    }
}

/// CSRF check of a mutating handler: the header must equal the session's token, compared in constant time.
fn check_csrf(headers: &HeaderMap, auth: &AuthSession) -> Result<(), PushHttpError> {
    let supplied = headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if !supplied.is_empty() && constant_time_eq(supplied, &auth.csrf_token) {
        Ok(())
    } else {
        Err(err(StatusCode::FORBIDDEN, "forbidden", "missing or invalid CSRF token"))
    }
}

/// `POST push/subscriptions`: stores a subscription after the endpoint passes the address checks.
async fn subscribe(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Json(body): Json<PushSubscribeRequest>,
) -> Result<(StatusCode, Json<PushSubscriptionResponse>), PushHttpError> {
    check_csrf(&headers, &auth)?;
    let notifier = state.notifier.clone().ok_or_else(push_disabled)?;
    let sub =
        notifier.add_subscription(&body.endpoint, &body.p256dh, &body.auth).await.map_err(from_sched)?;
    Ok((StatusCode::CREATED, Json(PushSubscriptionResponse { id: sub.id })))
}

/// `GET push/subscriptions`: the stored subscriptions as id and endpoint. The keys are not listed. The guard checks the
/// pairing; a read needs no CSRF header.
async fn list_subscriptions(
    State(state): State<AppState>,
) -> Result<Json<PushSubscriptionsResponse>, PushHttpError> {
    let notifier = state.notifier.clone().ok_or_else(push_disabled)?;
    let subscriptions = notifier.subscriptions().await.map_err(from_sched)?;
    let subscriptions = subscriptions
        .into_iter()
        .map(|sub| PushSubscriptionSummary { id: sub.id, endpoint: sub.endpoint })
        .collect();
    Ok(Json(PushSubscriptionsResponse { subscriptions }))
}

/// `DELETE push/subscriptions/{id}`: removes a subscription. 404 when the id is unknown.
async fn unsubscribe(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<StatusCode, PushHttpError> {
    check_csrf(&headers, &auth)?;
    let notifier = state.notifier.clone().ok_or_else(push_disabled)?;
    let removed = notifier.remove_subscription(&id).await.map_err(from_sched)?;
    if removed {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(err(StatusCode::NOT_FOUND, "not_found", "subscription not found"))
    }
}

/// `GET push/vapid-public-key`: the application server key the browser subscribes with.
async fn vapid_public_key(State(state): State<AppState>) -> Result<Json<VapidKeyResponse>, PushHttpError> {
    let notifier = state.notifier.clone().ok_or_else(push_disabled)?;
    Ok(Json(VapidKeyResponse { public_key: notifier.public_key().to_owned() }))
}

/// The push routes. Merged into the guarded set by `app.rs`.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::PUSH_SUBSCRIPTIONS, axum::routing::post(subscribe).get(list_subscriptions))
        .route(routes::PUSH_SUBSCRIPTION, delete(unsubscribe))
        .route(routes::PUSH_VAPID_PUBLIC_KEY, get(vapid_public_key))
}

/// Opens the notifier on the server's database and data directory. Push endpoints are checked with `resolver` (the
/// system resolver in production, a fixed answer in tests).
///
/// # Errors
///
/// Fails if the subscription store or the VAPID key cannot be opened. The caller logs it and runs without push.
pub(crate) fn open_notifier(
    data_dir: &std::path::Path,
    db: &std::path::Path,
    sender: Option<std::sync::Arc<dyn dirigent_sched::notify::PushSender>>,
    resolver: std::sync::Arc<dyn dirigent_sched::notify::Resolver>,
) -> Result<std::sync::Arc<dirigent_sched::notify::Notifier>, dirigent_sched::SchedError> {
    use dirigent_sched::notify::{Notifier, SubscriptionStore, ensure_vapid};
    let Some(sender) = sender else {
        return Notifier::open(db, data_dir, resolver).map(std::sync::Arc::new);
    };
    // An injected sender (tests): the same store and VAPID key as `Notifier::open`, with the sender replaced.
    let store = SubscriptionStore::open(db)?;
    let secrets = dirigent_store::SecretStore::open(data_dir, None)
        .map_err(|e| dirigent_sched::SchedError::Io(format!("secret store: {e}")))?;
    let vapid = ensure_vapid(&secrets)?;
    Ok(std::sync::Arc::new(Notifier::with_parts(store, vapid, sender, resolver)))
}
