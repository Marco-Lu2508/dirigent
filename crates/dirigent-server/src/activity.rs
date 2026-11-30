//! Session activity: the last finished piece of work of each session, and the unhandled marks the user clears.
//! The hook sets the mark after each batch; the routes clear marks and publish `ActivityChanged`.

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::routing::post;
use dirigent_protocol::api::{Ack, ActivityClearRequest, ErrorCode};
use dirigent_protocol::routes;
use dirigent_types::{
    ActivityMark, ActivityOutcome, SessionEvent, SessionEventKind, SessionId, SessionState, StopReason,
};
use futures::future::BoxFuture;

use crate::app::AppState;
use crate::error::HttpError;
use crate::hooks::{HookCtx, SessionHook};
use crate::sessions::{blocking, now_ms};

/// The activity hook: records how each finished turn ended.
pub(crate) fn hook() -> Arc<dyn SessionHook> {
    Arc::new(ActivityHook)
}

/// Sets the activity mark of a session when a turn ends or the session fails.
struct ActivityHook;

impl SessionHook for ActivityHook {
    fn after<'a>(
        &'a self,
        ctx: &'a HookCtx<'a>,
        id: &'a SessionId,
        batch: &'a [SessionEventKind],
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let Some(outcome) = outcome_of(ctx, batch) else {
                return;
            };
            let at_ms = now_ms();
            let store = Arc::clone(&ctx.state.store);
            let stored_id = id.clone();
            if let Err(err) = blocking(move || store.mark_activity(&stored_id, outcome, at_ms)).await {
                tracing::error!(session = %id, error = %err.0.message, "could not record activity");
                return;
            }
            let mark = ActivityMark { at_ms, outcome, unhandled: true };
            let kind = SessionEventKind::ActivityChanged(mark);
            ctx.state.hub.publish(SessionEvent { session_id: id.clone(), kind });
        })
    }
}

/// The outcome a batch produces, if any. A `Failed` state in the batch wins over a turn end in the same batch.
fn outcome_of(ctx: &HookCtx<'_>, batch: &[SessionEventKind]) -> Option<ActivityOutcome> {
    if batch.iter().any(|k| matches!(k, SessionEventKind::StateChanged(SessionState::Failed { .. }))) {
        return Some(ActivityOutcome::Failed);
    }
    let end = ctx.turn_end.as_ref()?;
    Some(match &end.stop_reason {
        Some(StopReason::Cancelled) => ActivityOutcome::Cancelled,
        // No `TurnEnded` arrived: the turn ended in an error.
        None => ActivityOutcome::Failed,
        Some(_) => ActivityOutcome::Finished,
    })
}

/// The activity routes.
pub(crate) fn router() -> Router<AppState> {
    Router::new().route(routes::ACTIVITY_CLEAR, post(clear))
}

/// `POST /api/v1/activity/clear`: marks the given sessions' activity as handled. An empty list clears every handled
/// entry; busy sessions are left alone.
///
/// # Errors
///
/// `NotFound` for an unknown explicit id, `Conflict` for a busy explicit id, `Internal` for storage errors.
pub async fn clear(
    State(state): State<AppState>,
    Json(req): Json<ActivityClearRequest>,
) -> Result<Json<Ack>, HttpError> {
    for id in &req.session_ids {
        let store = Arc::clone(&state.store);
        let lookup = id.clone();
        let info = blocking(move || store.get_session(&lookup)).await?;
        let info = info.ok_or_else(|| HttpError::new(ErrorCode::NotFound, "session not found"))?;
        if info.state.is_busy() {
            return Err(HttpError::new(ErrorCode::Conflict, "session is busy"));
        }
    }
    let store = Arc::clone(&state.store);
    let ids = req.session_ids;
    let changed = blocking(move || store.clear_activity(&ids)).await?;
    for id in changed {
        let store = Arc::clone(&state.store);
        let lookup = id.clone();
        let info = blocking(move || store.get_session(&lookup)).await?;
        if let Some(mark) = info.and_then(|i| i.activity) {
            let cleared = ActivityMark { unhandled: false, ..mark };
            let kind = SessionEventKind::ActivityChanged(cleared);
            state.hub.publish(SessionEvent { session_id: id, kind });
        }
    }
    Ok(Json(Ack::OK))
}
