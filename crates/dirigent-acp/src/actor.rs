//! The command loop that runs inside the connection: prompts and cancels.
//!
//! Prompts run in spawned tasks so that cancels and permission answers are handled while a turn is running.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use agent_client_protocol::Agent;
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{
    CancelNotification, ContentBlock, PromptRequest, SessionId, TextContent,
};
use dirigent_types::StopReason;
use tokio::sync::{mpsc, oneshot};

use crate::error::AcpError;
use crate::mapping::stop_reason;
use crate::permissions::cancel_all;
use crate::shared::{Shared, lock};

/// Work sent from [`crate::AcpSession`] to the connection task.
pub(crate) enum Command {
    /// Starts a prompt turn. The reply arrives when the turn ends.
    Prompt {
        /// The prompt text, sent as one text block.
        text: String,
        /// Receives the stop reason or the error that ended the turn.
        reply: oneshot::Sender<Result<StopReason, AcpError>>,
    },
    /// Sends `session/cancel` and resolves pending permission requests as cancelled.
    Cancel {
        /// Receives the outcome of sending the notification.
        reply: oneshot::Sender<Result<(), AcpError>>,
    },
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
            Command::Prompt { text, reply } => start_prompt(&cx, &shared, &session_id, text, reply),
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
    text: String,
    reply: oneshot::Sender<Result<StopReason, AcpError>>,
) {
    let request = PromptRequest::new(session_id.clone(), vec![ContentBlock::Text(TextContent::new(text))]);
    let cx_task = cx.clone();
    let shared_task = shared.clone();
    let spawned = cx.spawn(async move {
        let outcome = cx_task.send_request(request).block_task().await;
        cancel_all(&shared_task);
        lock(&shared_task.mapper).reset();
        shared_task.busy.store(false, Ordering::SeqCst);
        let mapped = match outcome {
            Ok(response) => Ok(stop_reason(response.stop_reason)),
            Err(_) if shared_task.closed.load(Ordering::SeqCst) => Err(AcpError::Closed),
            Err(error) => Err(AcpError::Protocol(error.to_string())),
        };
        // The caller may have dropped its future; the turn has ended either way.
        let _ = reply.send(mapped);
        Ok(())
    });
    if spawned.is_err() {
        shared.busy.store(false, Ordering::SeqCst);
    }
}
