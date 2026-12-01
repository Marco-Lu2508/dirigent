//! The session queue (CV-12): prompts that wait for a busy session, and steering into a running turn.
//!
//! Items live in the store; every change publishes `QueueChanged`. The flush hook sends the first item once a turn
//! has ended normally. A cancel (when configured), a failed turn, or a failed or closed agent pauses the queue.

use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex, OnceLock, PoisonError};

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use dirigent_drivers::{DriverError, SessionCommand};
use dirigent_protocol::api::{
    ErrorCode, QueueAddRequest, QueueItemRef, QueueReorderRequest, QueueResponse, QueueUpdateRequest,
    SessionRef, SteerRequest, SteerResponse,
};
use dirigent_protocol::routes;
use dirigent_store::StoreError;
use dirigent_types::{
    AgentCapabilities, AttachmentId, AttachmentKind, AttachmentMeta, NoticeLevel, PromptInput, QueueItemId,
    QueueState, QueuedMessage, SessionEvent, SessionEventKind, SessionId, SessionInfo, SessionState,
    SteerMode, StopReason, TranscriptItem,
};
use futures::future::BoxFuture;
use tokio::sync::{Mutex, oneshot};

use crate::app::AppState;
use crate::attachments;
use crate::commands::driver_error;
use crate::error::HttpError;
use crate::hooks::{HookCtx, SessionHook};
use crate::prompt::{PromptCall, PromptOrigin, send_prompt};
use crate::sessions::now_ms;

/// Largest message the queue accepts, in bytes of the text as sent.
const MAX_TEXT_BYTES: usize = 100 * 1024;

/// Runs a store call on the blocking pool. A store conflict answers 409 and a missing row 404 here; the generic
/// mapping would answer 500 for both.
async fn run<T, F>(f: F) -> Result<T, HttpError>
where
    F: FnOnce() -> Result<T, StoreError> + Send + 'static,
    T: Send + 'static,
{
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(StoreError::Conflict(message))) => Err(HttpError::new(ErrorCode::Conflict, message)),
        Ok(Err(StoreError::NotFound(_))) => Err(not_found()),
        Ok(Err(other)) => Err(HttpError::from(other)),
        Err(_) => Err(HttpError::internal()),
    }
}

fn not_found() -> HttpError {
    HttpError::new(ErrorCode::NotFound, "not found")
}

/// Checks a direct prompt against the queue: a queue with items that is not paused holds it back.
///
/// # Errors
///
/// `Conflict` when the queue is not empty and not paused, `Internal` when the store fails.
pub fn gate_direct_prompt(state: &AppState, id: &SessionId) -> Result<(), HttpError> {
    let queue = state.store.queue_load(id).map_err(|_| HttpError::internal())?;
    if queue.items.is_empty() || queue.paused {
        return Ok(());
    }
    Err(HttpError::new(ErrorCode::Conflict, "The queue is not empty; add the message to the queue."))
}

/// The queue routes.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::QUEUE_ADD, post(add))
        .route(routes::QUEUE_UPDATE, post(update))
        .route(routes::QUEUE_REMOVE, post(remove))
        .route(routes::QUEUE_REORDER, post(reorder))
        .route(routes::QUEUE_CLEAR, post(clear))
        .route(routes::QUEUE_RESUME, post(resume))
        .route(routes::STEER, post(steer))
}

/// `POST /api/v1/sessions/queue/add`.
///
/// # Errors
///
/// See [`add_message`].
async fn add(
    State(state): State<AppState>,
    Json(req): Json<QueueAddRequest>,
) -> Result<Json<QueueResponse>, HttpError> {
    let queue = add_message(&state, req).await?;
    Ok(Json(QueueResponse { queue }))
}

/// Adds a message to the queue, or sends it at once when the session is live, idle, and its queue is empty and
/// not paused.
///
/// # Errors
///
/// `BadRequest` for empty or over-long text, `NotFound` for an unknown session or attachment, `Conflict` for an
/// archived session or a full queue, `Unsupported` for an image the agent does not take.
async fn add_message(state: &AppState, req: QueueAddRequest) -> Result<QueueState, HttpError> {
    let text = checked_text(&req.text, req.attachments.len())?;
    let info = load_session(state, &req.session_id).await?;
    if info.archived_at_ms.is_some() {
        return Err(HttpError::new(ErrorCode::Conflict, "The session is archived."));
    }
    let caps = load_capabilities(state, &req.session_id).await?;
    let metas = check_attachments(state, &req.attachments, &caps).await?;

    // Decide under the flush lock, on a fresh state. A session turns idle by storing the state first and flushing
    // after, so with the lock held either that flush runs after the push below and sends the message, or the state
    // read here already sees `Idle` and the message goes out at once. Without the lock, a session that turned idle
    // during the reads above left the message queued with no flush to come.
    let lock = flush_lock(&req.session_id);
    let _guard = lock.lock().await;
    let info = load_session(state, &req.session_id).await?;
    // Read after the state and before the queue: a turn end stores `Idle` first and pauses or flushes after, and
    // `settling` covers that gap, so an `Idle` seen here with `settling` false comes with the queue's final pause flag.
    let settling = state.sessions.is_settling(&req.session_id);
    let queue = load_queue(state, &req.session_id).await?;
    let idle = info.state == SessionState::Idle && state.sessions.is_live(&req.session_id) && !settling;
    if idle && queue.items.is_empty() && !queue.paused {
        let call = PromptCall {
            text: text.clone(),
            attachments: req.attachments.clone(),
            origin: PromptOrigin::Queue,
        };
        match send_prompt(state, &req.session_id, call).await {
            Ok(()) => return changed(state, &req.session_id).await,
            // The stored state lagged behind the agent (a turn just started, or the session is still starting):
            // queue the message instead; the turn end sends it.
            Err(err) if err.0.code == ErrorCode::Conflict => {}
            Err(err) => return Err(err),
        }
    }

    let item = QueuedMessage {
        id: QueueItemId::new(uuid::Uuid::now_v7().to_string()),
        text,
        attachments: metas,
        created_at_ms: now_ms(),
    };
    let store = Arc::clone(&state.store);
    let target = req.session_id.clone();
    run(move || store.queue_push(&target, &item)).await?;
    changed(state, &req.session_id).await
}

/// Validates message text: at most 100 KiB, and non-empty unless attachments are given. Returns the trimmed text.
fn checked_text(text: &str, attachment_count: usize) -> Result<String, HttpError> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(HttpError::new(ErrorCode::BadRequest, "The message is longer than 100 KiB."));
    }
    let trimmed = text.trim();
    if trimmed.is_empty() && attachment_count == 0 {
        return Err(HttpError::new(ErrorCode::BadRequest, "The message is empty."));
    }
    Ok(trimmed.to_owned())
}

/// Loads the stored session; `NotFound` when it does not exist.
async fn load_session(state: &AppState, id: &SessionId) -> Result<SessionInfo, HttpError> {
    let store = Arc::clone(&state.store);
    let target = id.clone();
    run(move || store.get_session(&target)).await?.ok_or_else(not_found)
}

/// The capabilities last reported for the session (defaults until its driver started).
async fn load_capabilities(state: &AppState, id: &SessionId) -> Result<AgentCapabilities, HttpError> {
    let store = Arc::clone(&state.store);
    let target = id.clone();
    Ok(run(move || store.get_detail(&target)).await?.capabilities)
}

/// Loads the queue of a session from the store.
async fn load_queue(state: &AppState, id: &SessionId) -> Result<QueueState, HttpError> {
    let store = Arc::clone(&state.store);
    let target = id.clone();
    run(move || store.queue_load(&target)).await
}

/// Loads the queue, publishes it as `QueueChanged` and returns it. A live session publishes through its own
/// stream; a stored session publishes on the hub alone.
async fn changed(state: &AppState, id: &SessionId) -> Result<QueueState, HttpError> {
    let queue = load_queue(state, id).await?;
    let kind = SessionEventKind::QueueChanged(queue.clone());
    if state.sessions.is_live(id) {
        state.sessions.emit(id, vec![kind]).await?;
    } else {
        let _ = state.hub.publish(SessionEvent { session_id: id.clone(), kind });
    }
    Ok(queue)
}

/// Checks that every attachment exists, and that an image is only taken by an agent that accepts images.
///
/// # Errors
///
/// `NotFound` for an unknown id, `Unsupported` for an image the agent does not accept.
async fn check_attachments(
    state: &AppState,
    ids: &[AttachmentId],
    caps: &AgentCapabilities,
) -> Result<Vec<AttachmentMeta>, HttpError> {
    let mut metas = Vec::with_capacity(ids.len());
    for id in ids {
        let store = Arc::clone(&state.store);
        let target = id.clone();
        let record = run(move || store.attachment_get(&target)).await?.ok_or_else(not_found)?;
        if matches!(record.meta.kind, AttachmentKind::Image) && !caps.image_prompts {
            return Err(HttpError::new(ErrorCode::Unsupported, "This agent does not accept images."));
        }
        metas.push(record.meta);
    }
    Ok(metas)
}

/// `POST /api/v1/sessions/steer`.
///
/// # Errors
///
/// See [`steer_message`].
async fn steer(
    State(state): State<AppState>,
    Json(req): Json<SteerRequest>,
) -> Result<Json<SteerResponse>, HttpError> {
    let mode = steer_message(&state, req).await?;
    Ok(Json(SteerResponse { mode }))
}

/// Sends a message into the running turn. Without a running turn the message is sent as a prompt instead.
///
/// # Errors
///
/// `NotFound` for an unknown session, `Conflict` when it is not live, `Unsupported` (422) when the agent cannot
/// steer or does not take an image, plus the errors of [`send_prompt`].
async fn steer_message(state: &AppState, req: SteerRequest) -> Result<SteerMode, HttpError> {
    let id = req.session_id.clone();
    load_session(state, &id).await?;
    let Some((commands, caps)) = state.sessions.live_commands(&id) else {
        return Err(HttpError::new(ErrorCode::Conflict, "The session is not running."));
    };
    if !caps.steer {
        return Err(HttpError::new(
            ErrorCode::Unsupported,
            "This agent cannot take messages while it works. Queue the message instead.",
        ));
    }
    check_attachments(state, &req.attachments, &caps).await?;
    let resolved = attachments::resolve(state, &req.attachments, &caps).await?;
    let (reply, outcome) = oneshot::channel();
    let input = PromptInput { text: req.text.clone(), attachments: resolved, context: None };
    let closed = || HttpError::new(ErrorCode::Conflict, "session is closed");
    commands.send(SessionCommand::Steer { input, reply }).await.map_err(|_| closed())?;
    match outcome.await {
        Ok(Ok(mode)) => Ok(mode),
        Ok(Err(DriverError::NoActiveTurn)) => {
            let call =
                PromptCall { text: req.text, attachments: req.attachments, origin: PromptOrigin::User };
            send_prompt(state, &id, call).await?;
            Ok(SteerMode::SentAsPrompt)
        }
        Ok(Err(err)) => Err(driver_error(&err)),
        Err(_) => Err(closed()),
    }
}

/// Finds a queued message by id.
///
/// # Errors
///
/// `NotFound` when the queue holds no item with that id.
fn find_item(queue: &QueueState, item: &QueueItemId) -> Result<QueuedMessage, HttpError> {
    queue.items.iter().find(|m| &m.id == item).cloned().ok_or_else(not_found)
}

/// `POST /api/v1/sessions/queue/update`: replaces the text of a queued message, keeping its place.
///
/// # Errors
///
/// `BadRequest` for empty or over-long text, `NotFound` for an unknown item.
async fn update(
    State(state): State<AppState>,
    Json(req): Json<QueueUpdateRequest>,
) -> Result<Json<QueueResponse>, HttpError> {
    let queue = load_queue(&state, &req.session_id).await?;
    let mut item = find_item(&queue, &req.item_id)?;
    item.text = checked_text(&req.text, item.attachments.len())?;
    let store = Arc::clone(&state.store);
    let target = req.session_id.clone();
    run(move || store.queue_update(&target, &item)).await?;
    let queue = changed(&state, &req.session_id).await?;
    Ok(Json(QueueResponse { queue }))
}

/// `POST /api/v1/sessions/queue/remove`: removes one queued message.
///
/// # Errors
///
/// `NotFound` for an unknown item.
async fn remove(
    State(state): State<AppState>,
    Json(req): Json<QueueItemRef>,
) -> Result<Json<QueueResponse>, HttpError> {
    let queue = load_queue(&state, &req.session_id).await?;
    find_item(&queue, &req.item_id)?;
    let store = Arc::clone(&state.store);
    let target = req.session_id.clone();
    run(move || store.queue_remove(&target, &req.item_id)).await?;
    let queue = changed(&state, &req.session_id).await?;
    Ok(Json(QueueResponse { queue }))
}

/// `POST /api/v1/sessions/queue/reorder`: puts the queue in the given order.
///
/// # Errors
///
/// `Conflict` when the order is not a permutation of the queue's items.
async fn reorder(
    State(state): State<AppState>,
    Json(req): Json<QueueReorderRequest>,
) -> Result<Json<QueueResponse>, HttpError> {
    let store = Arc::clone(&state.store);
    let target = req.session_id.clone();
    run(move || store.queue_reorder(&target, &req.order)).await?;
    let queue = changed(&state, &req.session_id).await?;
    Ok(Json(QueueResponse { queue }))
}

/// `POST /api/v1/sessions/queue/clear`: removes every queued message.
///
/// # Errors
///
/// `Internal` when the store fails.
async fn clear(
    State(state): State<AppState>,
    Json(req): Json<SessionRef>,
) -> Result<Json<QueueResponse>, HttpError> {
    let store = Arc::clone(&state.store);
    let target = req.session_id.clone();
    run(move || store.queue_clear(&target)).await?;
    let queue = changed(&state, &req.session_id).await?;
    Ok(Json(QueueResponse { queue }))
}

/// `POST /api/v1/sessions/queue/resume`: unpauses the queue and, on a live idle session, sends the first message.
///
/// # Errors
///
/// `NotFound` for an unknown session.
async fn resume(
    State(state): State<AppState>,
    Json(req): Json<SessionRef>,
) -> Result<Json<QueueResponse>, HttpError> {
    let info = load_session(&state, &req.session_id).await?;
    let store = Arc::clone(&state.store);
    let target = req.session_id.clone();
    run(move || store.queue_set_paused(&target, false)).await?;
    changed(&state, &req.session_id).await?;
    // A closed or failed session has no driver: start it lazily (resolves once Idle), then flush below.
    let stopped = matches!(info.state, SessionState::Closed | SessionState::Failed { .. });
    if stopped && !state.sessions.is_live(&req.session_id) {
        crate::resume::ensure_live(&state, &req.session_id).await?;
    }
    // A running turn flushes the queue itself when it ends; sending now would only be refused as busy.
    if (stopped || info.state == SessionState::Idle) && state.sessions.is_live(&req.session_id) {
        flush(state.clone(), req.session_id.clone()).await;
    }
    let queue = changed(&state, &req.session_id).await?;
    Ok(Json(QueueResponse { queue }))
}

/// Process-wide flush locks: one flush per session at a time.
static FLUSH_LOCKS: OnceLock<StdMutex<HashMap<SessionId, Arc<Mutex<()>>>>> = OnceLock::new();

/// The flush lock of a session, created on first use.
fn flush_lock(id: &SessionId) -> Arc<Mutex<()>> {
    let map = FLUSH_LOCKS.get_or_init(|| StdMutex::new(HashMap::new()));
    let mut map = map.lock().unwrap_or_else(PoisonError::into_inner);
    Arc::clone(map.entry(id.clone()).or_default())
}

/// Sends the first queued message of a live session, when the queue is not paused. On acceptance the message
/// leaves the queue; a failed send pauses the queue and adds an error notice.
async fn flush(state: AppState, id: SessionId) {
    let lock = flush_lock(&id);
    let _guard = lock.lock().await;
    let Ok(queue) = load_queue(&state, &id).await else { return };
    if queue.paused {
        return;
    }
    let Some(item) = queue.items.first().cloned() else { return };
    let attachments = item.attachments.iter().map(|m| m.id.clone()).collect();
    let call = PromptCall { text: item.text.clone(), attachments, origin: PromptOrigin::Queue };
    match send_prompt(&state, &id, call).await {
        Ok(()) => {
            let store = Arc::clone(&state.store);
            let target = id.clone();
            if run(move || store.queue_remove(&target, &item.id)).await.is_err() {
                return;
            }
            let _ = changed(&state, &id).await;
        }
        // Busy, still starting or closed: the message stays queued, and the next turn end or resume sends it.
        Err(err) if err.0.code == ErrorCode::Conflict => {
            tracing::debug!(session = %id, error = %err.0.message, "queued message not sent yet");
        }
        Err(err) => {
            pause(&state, &id).await;
            let text = format!("The queued message could not be sent: {}", err.0.message);
            let notice = TranscriptItem::Notice { level: NoticeLevel::Error, text };
            if let Err(err) = state.sessions.emit(&id, vec![SessionEventKind::ItemAdded(notice)]).await {
                tracing::warn!(session = %id, error = %err.0.message, "could not record queue error notice");
            }
        }
    }
}

/// Pauses a session's queue and publishes the change. Errors are logged; the caller has no way to act on them.
async fn pause(state: &AppState, id: &SessionId) {
    let store = Arc::clone(&state.store);
    let target = id.clone();
    if run(move || store.queue_set_paused(&target, true)).await.is_ok() {
        let _ = changed(state, id).await;
    }
}

/// The queue hook: flushes the queue when a turn ends normally, pauses it after a cancel (when configured), an
/// error, or a failed or closed agent.
struct QueueHook;

impl SessionHook for QueueHook {
    fn after<'a>(
        &'a self,
        ctx: &'a HookCtx<'a>,
        id: &'a SessionId,
        batch: &'a [SessionEventKind],
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let lost = batch.iter().any(|k| {
                matches!(
                    k,
                    SessionEventKind::StateChanged(SessionState::Failed { .. } | SessionState::Closed)
                )
            });
            if lost {
                pause(ctx.state, id).await;
                return;
            }
            if !batch.iter().any(|k| matches!(k, SessionEventKind::StateChanged(SessionState::Idle))) {
                return;
            }
            let pause_now = match ctx.turn_end.as_ref() {
                // The turn ended in an error: no `TurnEnded` was sent.
                Some(end) if end.stop_reason.is_none() => true,
                Some(end) if end.stop_reason == Some(StopReason::Cancelled) => {
                    ctx.state.settings.get().conversation.queue_pause_after_cancel
                }
                // A normal end, or a start or resume (no turn end).
                _ => false,
            };
            if pause_now {
                pause(ctx.state, id).await;
            } else {
                // Spawned: the forwarder that runs this hook must keep reading the agent's events meanwhile.
                tokio::spawn(flush(ctx.state.clone(), id.clone()));
            }
        })
    }
}

/// The queue hook, registered in [`crate::hooks::all_hooks`].
pub(crate) fn hook() -> Arc<dyn SessionHook> {
    Arc::new(QueueHook)
}
