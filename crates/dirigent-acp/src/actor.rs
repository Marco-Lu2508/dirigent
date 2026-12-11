//! The command loop that runs inside the connection: prompts and cancels.
//!
//! Prompts run in spawned tasks so that cancels and permission answers are handled while a turn is running.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{
    CancelNotification, ContentBlock, PromptRequest, SessionConfigOptionValue, SessionId,
    SetSessionConfigOptionRequest, SetSessionModeRequest,
};
use agent_client_protocol::{Agent, UntypedMessage};
use dirigent_types::{NoticeLevel, SessionControls, SessionEventKind, StopReason, TranscriptItem};
use tokio::sync::{mpsc, oneshot};

use crate::error::AcpError;
use crate::mapping::stop_reason;
use crate::permissions::cancel_all;
use crate::shared::{Shared, lock};

/// Work sent from [`crate::AcpSession`] to the connection task.
pub(crate) enum Command {
    /// Starts a prompt turn. The reply arrives when the turn ends.
    Prompt {
        /// The content blocks of the prompt.
        blocks: Vec<ContentBlock>,
        /// Receives the stop reason or the error that ended the turn.
        reply: oneshot::Sender<Result<StopReason, AcpError>>,
    },
    /// Sends a prompt that is not a turn of its own: no busy flag, no turn bookkeeping. The reply arrives when the
    /// agent answers it.
    SidePrompt {
        /// The content blocks of the prompt.
        blocks: Vec<ContentBlock>,
        /// Receives the stop reason or the error of the request.
        reply: oneshot::Sender<Result<StopReason, AcpError>>,
    },
    /// Sends `session/cancel` and resolves pending permission requests as cancelled.
    Cancel {
        /// Receives the outcome of sending the notification.
        reply: oneshot::Sender<Result<(), AcpError>>,
    },
    /// Changes one control with the call its source needs. The reply arrives when the agent has answered.
    SetControl {
        /// The validated change.
        change: ControlChange,
        /// Receives the outcome.
        reply: oneshot::Sender<Result<(), AcpError>>,
    },
    /// Sends the untyped `dirigent/ping` health probe. The reply arrives when the agent
    /// answered or the probe timed out; agents without the method answer an error, which
    /// is a valid (honest) probe outcome, not a failed session.
    Healthcheck {
        /// Receives whether the agent answered the probe.
        reply: oneshot::Sender<Result<(), AcpError>>,
    },
}

/// A validated control change, ready to be sent.
#[derive(Debug, Clone)]
pub(crate) enum ControlChange {
    /// `session/set_config_option`.
    Config {
        /// The option id.
        id: String,
        /// The new value.
        value: SessionConfigOptionValue,
    },
    /// `session/set_mode`.
    Mode(String),
    /// The untyped `session/set_model`.
    LegacyModel(String),
}

/// Serves commands until every sender is dropped. Each prompt is driven from its own spawned task.
pub(crate) async fn serve(
    cx: ConnectionTo<Agent>,
    shared: Arc<Shared>,
    session_id: SessionId,
    mut commands: mpsc::UnboundedReceiver<Command>,
) {
    while let Some(command) = commands.recv().await {
        match command {
            Command::Prompt { blocks, reply } => start_prompt(&cx, &shared, &session_id, blocks, reply),
            Command::SidePrompt { blocks, reply } => {
                start_side_prompt(&cx, &shared, &session_id, blocks, reply);
            }
            Command::SetControl { change, reply } => {
                start_set_control(&cx, &shared, &session_id, change, reply);
            }
            Command::Healthcheck { reply } => {
                start_healthcheck(&cx, &shared, reply);
            }
            Command::Cancel { reply } => {
                let sent = cx
                    .send_notification(CancelNotification::new(session_id.clone()))
                    .map_err(|error| AcpError::Protocol(error.to_string()));
                cancel_all(&shared);
                // The receiver may have given up; nothing else depends on the reply.
                let _ = reply.send(sent);
            }
        }
    }
}

/// Spawns the prompt turn. If the task cannot be spawned, the reply is dropped and the caller sees `Closed`.
fn start_prompt(
    cx: &ConnectionTo<Agent>,
    shared: &Arc<Shared>,
    session_id: &SessionId,
    blocks: Vec<ContentBlock>,
    reply: oneshot::Sender<Result<StopReason, AcpError>>,
) {
    let request = PromptRequest::new(session_id.clone(), blocks);
    let cx_task = cx.clone();
    let shared_task = shared.clone();
    let spawned = cx.spawn(async move {
        let outcome = cx_task.send_request(request).block_task().await;
        cancel_all(&shared_task);
        let flushed = lock(&shared_task.mapper).finish_turn();
        for event in flushed {
            shared_task.emit(event);
        }
        let mapped = match outcome {
            Ok(response) => Ok(stop_reason(response.stop_reason)),
            Err(_) if shared_task.closed.load(Ordering::SeqCst) => Err(AcpError::Closed),
            Err(error) => {
                announce_recovery(&shared_task, &error);
                Err(AcpError::Protocol(error.to_string()))
            }
        };
        // Turn-end barrier: every event emitted above (final chunks, `PermissionResolved` from
        // `cancel_all`, the mapper flush, a recovery notice) must sit in the bounded consumer channel
        // before the caller is answered, so the consumer's drain at turn end cannot miss the tail and
        // emit `Idle` ahead of it. The flush is acknowledged by the forwarder; if it is gone, it returns.
        shared_task.flush_ack().await;
        shared_task.busy.store(false, Ordering::SeqCst);
        // The caller may have dropped its future; the turn has ended either way.
        let _ = reply.send(mapped);
        Ok(())
    });
    if spawned.is_err() {
        shared.busy.store(false, Ordering::SeqCst);
    }
}

/// Spawns a side prompt: the request goes out and its answer comes back, and nothing else about the session changes
/// (no busy flag, no mapper reset, no permission cancellation: the turn that runs meanwhile is not affected).
fn start_side_prompt(
    cx: &ConnectionTo<Agent>,
    shared: &Arc<Shared>,
    session_id: &SessionId,
    blocks: Vec<ContentBlock>,
    reply: oneshot::Sender<Result<StopReason, AcpError>>,
) {
    let request = PromptRequest::new(session_id.clone(), blocks);
    let cx_task = cx.clone();
    let shared_task = shared.clone();
    // If the task cannot be spawned the reply is dropped and the caller sees `Closed`.
    let _ = cx.spawn(async move {
        let mapped = match cx_task.send_request(request).block_task().await {
            Ok(response) => Ok(stop_reason(response.stop_reason)),
            Err(_) if shared_task.closed.load(Ordering::SeqCst) => Err(AcpError::Closed),
            Err(error) => Err(AcpError::Protocol(error.to_string())),
        };
        // The caller may have dropped its future.
        let _ = reply.send(mapped);
        Ok(())
    });
}

/// Sends the `dirigent/ping` health probe in its own task, so a hung agent cannot
/// block prompts, cancels and answers. The probe is untyped: ACP has no health
/// method, and an agent that does not know it answers `method not found`, which the
/// caller reads as "not pingable" ([`AcpError::UnknownCommand`]), never as a failure.
fn start_healthcheck(
    cx: &ConnectionTo<Agent>,
    shared: &Arc<Shared>,
    reply: oneshot::Sender<Result<(), AcpError>>,
) {
    let cx_task = cx.clone();
    let shared_task = shared.clone();
    // If the task cannot be spawned the reply is dropped and the caller sees `Closed`.
    let _ = cx.spawn(async move {
        if shared_task.closed.load(Ordering::SeqCst) {
            let _ = reply.send(Err(AcpError::Closed));
            return Ok(());
        }
        let params = serde_json::json!({});
        let outcome = match UntypedMessage::new("dirigent/ping", params) {
            Ok(message) => cx_task.send_request(message).block_task().await,
            Err(error) => Err(error),
        };
        let mapped = match outcome {
            Ok(_) => Ok(()),
            Err(_) if shared_task.closed.load(Ordering::SeqCst) => Err(AcpError::Closed),
            Err(error) => Err(AcpError::UnknownCommand(error.message.clone())),
        };
        let _ = reply.send(mapped);
        Ok(())
    });
}

/// Hermes answers a prompt for a turn it lost in a gateway restart with an error that names `/discard <id>`.
/// The text is shown as an error notice, so that the user sees the way out of the stuck session.
fn announce_recovery(shared: &Shared, error: &agent_client_protocol::Error) {
    let text = match &error.data {
        Some(serde_json::Value::String(text)) => text.clone(),
        _ => error.message.clone(),
    };
    if text.contains("/discard") {
        shared.emit(SessionEventKind::ItemAdded(TranscriptItem::Notice { level: NoticeLevel::Error, text }));
    }
}

/// Spawns the control change so that turns, cancels and answers are served meanwhile. On success the snapshot is
/// updated before the caller is answered, and `ControlsChanged` is emitted when it differs.
fn start_set_control(
    cx: &ConnectionTo<Agent>,
    shared: &Arc<Shared>,
    session_id: &SessionId,
    change: ControlChange,
    reply: oneshot::Sender<Result<(), AcpError>>,
) {
    let (cx_task, shared_task, session_id) = (cx.clone(), shared.clone(), session_id.clone());
    // If the task cannot be spawned the reply is dropped and the caller sees `Closed`.
    let _ = cx.spawn(async move {
        let outcome = send_change(&cx_task, &shared_task, session_id, change).await;
        let mapped = match outcome {
            Ok(snapshot) => {
                if let Some(snapshot) = snapshot {
                    shared_task.emit(SessionEventKind::ControlsChanged(snapshot));
                }
                Ok(())
            }
            Err(_) if shared_task.closed.load(Ordering::SeqCst) => Err(AcpError::Closed),
            Err(error) => Err(AcpError::Rejected(error.message)),
        };
        // The caller may have dropped its future.
        let _ = reply.send(mapped);
        Ok(())
    });
}

/// Sends the change and folds the agent's answer into the snapshot; returns the snapshot when it changed.
async fn send_change(
    cx: &ConnectionTo<Agent>,
    shared: &Shared,
    session_id: SessionId,
    change: ControlChange,
) -> Result<Option<SessionControls>, agent_client_protocol::Error> {
    match change {
        ControlChange::Config { id, value } => {
            let request = SetSessionConfigOptionRequest::new(session_id, id, value);
            let response = cx.send_request(request).block_task().await?;
            Ok(lock(&shared.controls).set_options(response.config_options))
        }
        ControlChange::Mode(mode) => {
            cx.send_request(SetSessionModeRequest::new(session_id, mode.clone())).block_task().await?;
            Ok(lock(&shared.controls).set_mode(mode.into()))
        }
        ControlChange::LegacyModel(model) => {
            let params = serde_json::json!({"sessionId": session_id, "modelId": model});
            let message = UntypedMessage::new("session/set_model", params)?;
            cx.send_request(message).block_task().await?;
            Ok(lock(&shared.controls).set_legacy_model(&model))
        }
    }
}
