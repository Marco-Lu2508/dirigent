//! Context usage, agent commands, capabilities and the agent's session binding. The hook keeps the stored
//! [`dirigent_types::SessionDetail`] current; the compact route asks the agent to compact its context.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use dirigent_drivers::SessionCommand;
use dirigent_protocol::api::{Ack, ErrorCode};
use dirigent_store::DetailPatch;
use dirigent_types::context::compaction_command;
use dirigent_types::{SessionEventKind, SessionId, SessionState};
use futures::future::BoxFuture;

use crate::app::AppState;
use crate::error::HttpError;
use crate::hooks::{HookCtx, SessionHook};
use crate::prompt::{PromptCall, PromptOrigin, send_prompt};
use crate::sessions::blocking;

/// The usage hook: drops empty usage reports, and stores usage, commands, capabilities and the agent binding.
pub(crate) fn hook() -> Arc<dyn SessionHook> {
    Arc::new(UsageHook)
}

/// The usage routes: `COMPACT_SESSION`.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new().route(dirigent_protocol::routes::COMPACT_SESSION, axum::routing::post(compact))
}

/// Context-usage hook. A `UsageUpdated` with a zero `used` or `size` carries no meter and is dropped before it is
/// stored or published.
struct UsageHook;

impl SessionHook for UsageHook {
    fn filter<'a>(&'a self, _id: &'a SessionId, batch: &'a mut Vec<SessionEventKind>) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            batch.retain(|kind| {
                !matches!(kind, SessionEventKind::UsageUpdated(usage) if usage.used == 0 || usage.size == 0)
            });
        })
    }

    fn after<'a>(
        &'a self,
        ctx: &'a HookCtx<'a>,
        id: &'a SessionId,
        batch: &'a [SessionEventKind],
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let mut patch = DetailPatch::default();
            let mut binding = None;
            let extras: Vec<SessionEventKind> = batch
                .iter()
                .filter(|kind| {
                    matches!(
                        kind,
                        SessionEventKind::ControlsChanged(_)
                            | SessionEventKind::GoalUpdated(_)
                            | SessionEventKind::AutonomyUpdated(_)
                            | SessionEventKind::RefinementUpdated(_)
                            | SessionEventKind::HeartbeatUpdated(_)
                            | SessionEventKind::SubagentsUpdated { .. }
                    )
                })
                .cloned()
                .collect();
            for kind in batch {
                match kind {
                    SessionEventKind::UsageUpdated(usage) => patch.usage = Some(usage.clone()),
                    SessionEventKind::CommandsChanged(commands) => patch.commands = Some(commands.clone()),
                    SessionEventKind::CapabilitiesChanged(caps) => patch.capabilities = Some(*caps),
                    SessionEventKind::AgentBound(bound) => binding = Some(bound.clone()),
                    _ => {}
                }
            }
            if patch == DetailPatch::default() && binding.is_none() && extras.is_empty() {
                return;
            }
            let store = Arc::clone(&ctx.state.store);
            let id = id.clone();
            let result = blocking(move || {
                if let Some(binding) = binding {
                    store.set_agent_binding(&id, Some(&binding))?;
                }
                if patch != DetailPatch::default() {
                    store.put_detail(&id, &patch)?;
                }
                if !extras.is_empty() {
                    store.apply_detail_events(&id, &extras)?;
                }
                Ok(())
            })
            .await;
            if let Err(err) = result {
                tracing::error!(error = %err.0.message, "could not store session detail");
            }
        })
    }
}

/// `POST /api/v1/sessions/compact`: asks the agent to compact the session's context through its compaction command.
///
/// # Errors
///
/// `NotFound` for an unknown session, `Unsupported` (422) when the agent advertises no compaction command, `Conflict`
/// (409) while a turn runs.
async fn compact(
    State(state): State<AppState>,
    Json(req): Json<dirigent_protocol::api::CompactRequest>,
) -> Result<Json<Ack>, HttpError> {
    let id = req.session_id.clone();
    let lookup = id.clone();
    let store = Arc::clone(&state.store);
    let loaded = blocking(move || {
        let Some(session) = store.get_session(&lookup)? else {
            return Ok(None);
        };
        Ok(Some((session, store.get_detail(&lookup)?)))
    })
    .await?;
    let Some((session, detail)) = loaded else {
        return Err(HttpError::new(ErrorCode::NotFound, "session not found"));
    };
    if detail.capabilities.compact {
        // The agent compacts natively (Prime): no slash command to send.
        if session.state != SessionState::Idle {
            return Err(HttpError::new(ErrorCode::Conflict, "Wait for the current turn to finish."));
        }
        let instructions = req.instructions;
        crate::passthrough::dispatch(&state, &id, |reply| SessionCommand::Compact { instructions, reply })
            .await?;
        return Ok(Json(Ack::OK));
    }
    let Some(command) = compaction_command(&detail.commands) else {
        return Err(HttpError::new(ErrorCode::Unsupported, "This agent has no compaction command."));
    };
    if session.state != SessionState::Idle {
        return Err(HttpError::new(ErrorCode::Conflict, "Wait for the current turn to finish."));
    }
    let text = format!("/{}", command.name.trim_start_matches('/'));
    send_prompt(&state, &id, PromptCall { text, attachments: Vec::new(), origin: PromptOrigin::Compact })
        .await?;
    Ok(Json(Ack::OK))
}
