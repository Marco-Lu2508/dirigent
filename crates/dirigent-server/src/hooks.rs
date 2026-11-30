//! Session hooks: code that sees every driver batch of every session.
//!
//! `forward` runs each hook's [`SessionHook::filter`] before a batch is stored, persists and publishes the batch,
//! then runs each hook's [`SessionHook::after`]. Hooks run in registration order. [`TurnTracker`] works out how a
//! turn ended, so hooks do not have to fold turn events themselves.

use std::sync::Arc;

use dirigent_types::{SessionEventKind, SessionId, SessionState, StopReason, TranscriptItem};
use futures::future::BoxFuture;

use crate::app::AppState;

/// How a turn ended. `stop_reason` is `None` when the turn ended in an error (no `TurnEnded` was sent).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnEnd {
    /// Why the turn ended, if the agent said so.
    pub stop_reason: Option<StopReason>,
}

/// What a hook sees after a batch was stored and published.
pub struct HookCtx<'a> {
    /// The server state.
    pub state: &'a AppState,
    /// Set on the batch that holds the `Idle` closing a turn.
    pub turn_end: Option<TurnEnd>,
}

/// A hook that sees every batch of every session. Both methods default to doing nothing.
pub trait SessionHook: Send + Sync {
    /// Runs before the batch is stored. May remove or change events; what is left is stored and published.
    fn filter<'a>(&'a self, _id: &'a SessionId, _batch: &'a mut Vec<SessionEventKind>) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }

    /// Runs after the batch was stored and published.
    fn after<'a>(
        &'a self,
        _ctx: &'a HookCtx<'a>,
        _id: &'a SessionId,
        _batch: &'a [SessionEventKind],
    ) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

/// Follows the turns of one session across batches.
///
/// A turn starts at `StateChanged(Running)` or `ItemAdded(UserMessage)`. The last `TurnEnded` of the turn is
/// remembered, and the `Idle` that closes the turn yields the [`TurnEnd`], even when `TurnEnded` came in an
/// earlier batch. An `Idle` with no running turn (start, resume) yields nothing.
#[derive(Debug, Default)]
pub struct TurnTracker {
    in_turn: bool,
    stop: Option<StopReason>,
}

impl TurnTracker {
    /// Folds a batch in and returns the turn end if the batch closes a turn.
    pub fn observe(&mut self, batch: &[SessionEventKind]) -> Option<TurnEnd> {
        let mut end = None;
        for kind in batch {
            match kind {
                SessionEventKind::StateChanged(SessionState::Running)
                | SessionEventKind::ItemAdded(TranscriptItem::UserMessage { .. }) => {
                    if !self.in_turn {
                        self.in_turn = true;
                        self.stop = None;
                    }
                }
                SessionEventKind::TurnEnded { stop_reason } => {
                    if self.in_turn {
                        self.stop = Some(stop_reason.clone());
                    }
                }
                SessionEventKind::StateChanged(SessionState::Idle) if self.in_turn => {
                    self.in_turn = false;
                    end = Some(TurnEnd { stop_reason: self.stop.take() });
                }
                _ => {}
            }
        }
        end
    }
}

/// Every hook the server registers, in the order they run. Feature modules add one entry each.
#[must_use]
pub fn all_hooks() -> Vec<Arc<dyn SessionHook>> {
    vec![
        crate::titles::hook(),
        crate::usage::hook(),
        crate::activity::hook(),
        crate::queue::hook(),
        crate::history::hook(),
    ]
}

/// A hook that does nothing. Placeholder for the feature hooks that later tasks fill in.
pub(crate) struct NoopHook;

impl SessionHook for NoopHook {}

/// Runs every hook's `filter` on a batch, in order.
pub(crate) async fn run_filters(
    hooks: &[Arc<dyn SessionHook>],
    id: &SessionId,
    batch: &mut Vec<SessionEventKind>,
) {
    for hook in hooks {
        hook.filter(id, batch).await;
    }
}

/// Runs every hook's `after` on a stored batch, in order.
pub(crate) async fn run_after(
    hooks: &[Arc<dyn SessionHook>],
    state: Option<&AppState>,
    id: &SessionId,
    turn_end: Option<TurnEnd>,
    batch: &[SessionEventKind],
) {
    let Some(state) = state else { return };
    let ctx = HookCtx { state, turn_end };
    for hook in hooks {
        hook.after(&ctx, id, batch).await;
    }
}
