//! Web Push hook (P3, CS12): turns a closed turn into `TurnEnd` and a session that waits for the user into
//! `NeedsInput`, and hands both to the notifier. Runs after the batch is stored and published, so the notifier never
//! delays a session's events. With no notifier (push did not open) or no subscriptions, it returns at once.

use std::sync::Arc;

use dirigent_sched::notify::NotifyEvent;
use dirigent_types::{SessionEventKind, SessionId, SessionState};
use futures::future::BoxFuture;

use crate::app::AppState;
use crate::hooks::{HookCtx, SessionHook};

/// The push hook, registered with the other session hooks in `hooks::all_hooks`.
pub(crate) fn hook() -> Arc<dyn SessionHook> {
    Arc::new(PushHook)
}

struct PushHook;

impl SessionHook for PushHook {
    fn after<'a>(
        &'a self,
        ctx: &'a HookCtx<'a>,
        id: &'a SessionId,
        batch: &'a [SessionEventKind],
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let Some(notifier) = ctx.state.notifier.clone() else { return };
            let events = events_of(ctx, id, batch);
            if events.is_empty() {
                return;
            }
            let notifier = notifier.clone();
            tokio::spawn(async move {
                for event in events {
                    notifier.on_event(&event).await;
                }
            });
        })
    }
}

/// The notify events of one batch: a turn end when the hook saw one, and a needs-input when the batch enters
/// `AwaitingInput`. The title is read from the session row, falling back to the session id.
fn events_of(ctx: &HookCtx<'_>, id: &SessionId, batch: &[SessionEventKind]) -> Vec<NotifyEvent> {
    let mut events = Vec::new();
    let title = title_of(ctx.state, id);
    if ctx.turn_end.is_some() {
        events.push(NotifyEvent::TurnEnd { session_id: id.to_string(), title: title.clone() });
    }
    if batch.iter().any(|kind| matches!(kind, SessionEventKind::StateChanged(SessionState::AwaitingInput))) {
        events.push(NotifyEvent::NeedsInput { session_id: id.to_string(), title });
    }
    events
}

/// The session's display title. Falls back to the id when the row is missing.
fn title_of(state: &AppState, id: &SessionId) -> String {
    match state.store.get_session(id) {
        Ok(Some(info)) => info.title,
        _ => id.to_string(),
    }
}
