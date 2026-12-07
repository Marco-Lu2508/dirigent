//! The per-session actor: owns one [`AcpSession`] and turns its commands and events into the driver event contract.

use std::collections::HashSet;

use dirigent_acp::{AcpError, AcpEvent, AcpSession};
use dirigent_types::transcript::{NoticeLevel, TranscriptItem};
use dirigent_types::{
    AgentCapabilities, AttachmentKind, ControlValue, MessageId, PermissionRequestId, PromptInput,
    SessionEventKind, SessionState, StopReason,
};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use self::events::is_closed;
use crate::{DriverError, SessionCommand};

mod events;

/// Outcome of one prompt turn as reported by the ACP client.
type TurnResult = Result<StopReason, AcpError>;

/// Receives the outcome of the running turn.
type TurnReceiver = oneshot::Receiver<TurnResult>;

/// The actor of one session. Runs as its own task until the session ends, which closes the event channel.
pub(crate) struct Actor {
    session: AcpSession,
    agent_events: mpsc::Receiver<AcpEvent>,
    commands: mpsc::Receiver<SessionCommand>,
    events: mpsc::Sender<SessionEventKind>,
    /// Set while a turn runs.
    turn: Option<TurnReceiver>,
    /// Permission requests not yet resolved.
    pending: HashSet<PermissionRequestId>,
    /// True while the session is in `AwaitingPermission`.
    awaiting: bool,
}

impl Actor {
    /// Creates the actor for an initialised session. The caller spawns [`Actor::run`].
    pub(crate) fn new(
        session: AcpSession,
        agent_events: mpsc::Receiver<AcpEvent>,
        commands: mpsc::Receiver<SessionCommand>,
        events: mpsc::Sender<SessionEventKind>,
    ) -> Self {
        Self { session, agent_events, commands, events, turn: None, pending: HashSet::new(), awaiting: false }
    }

    /// Serves commands and agent events until the session ends: closed, failed, or all handles dropped.
    pub(crate) async fn run(mut self) {
        loop {
            let keep_going = tokio::select! {
                command = self.commands.recv() => {
                    let Some(command) = command else {
                        self.close().await;
                        return;
                    };
                    self.handle_command(command).await
                },
                event = self.agent_events.recv() => match event {
                    Some(event) => self.handle_agent_event(event).await,
                    None => self.fail("agent event stream ended".to_owned()).await,
                },
                result = turn_result(&mut self.turn), if self.turn.is_some() => {
                    self.turn = None;
                    self.finish_turn(result).await
                }
            };
            if !keep_going {
                return;
            }
        }
    }

    /// Handles one command. Returns whether the session continues.
    async fn handle_command(&mut self, command: SessionCommand) -> bool {
        match command {
            SessionCommand::Prompt { text, accepted } => {
                self.start_turn(PromptInput::text(text), accepted).await
            }
            SessionCommand::PromptWith { input, accepted } => self.start_turn(input, accepted).await,
            SessionCommand::Cancel => {
                if self.turn.is_some()
                    && let Err(error) = self.session.cancel().await
                {
                    tracing::warn!(%error, "cancel was not delivered");
                }
                true
            }
            SessionCommand::AnswerPermission { request_id, option_id } => {
                if let Err(error) = self.session.answer_permission(&request_id, option_id) {
                    tracing::warn!(%error, "permission answer was rejected");
                }
                true
            }
            SessionCommand::Close => {
                self.close().await;
                false
            }
            SessionCommand::SetControl { control_id, value, reply } => {
                spawn_set_control(&self.session, control_id, value, reply);
                true
            }
            // Steering, compaction and questions arrive with the P1 ACP tasks (CV-03,
            // CV-04, CV-07, AGT-03, H4); until then the caller learns that this driver does not support them.
            command @ (SessionCommand::Steer { .. }
            | SessionCommand::Compact { .. }
            | SessionCommand::AnswerQuestion { .. }
            | SessionCommand::Subagent { .. }
            | SessionCommand::Extension { .. }
            | SessionCommand::Export { .. }
            | SessionCommand::AskDialog { .. }) => {
                let what = command.name();
                command.refuse(DriverError::Unsupported(what.to_owned()));
                true
            }
        }
    }

    /// Starts a turn if none is running, or answers `Busy`. The item is emitted only once the input is accepted.
    async fn start_turn(
        &mut self,
        input: PromptInput,
        accepted: oneshot::Sender<Result<(), DriverError>>,
    ) -> bool {
        if self.turn.is_some() {
            let _ = accepted.send(Err(DriverError::Busy));
            return true;
        }
        if let Err(error) = check_input(&input, &self.session.capabilities()) {
            let _ = accepted.send(Err(error));
            return true;
        }
        let message = TranscriptItem::UserMessage {
            id: MessageId::new(Uuid::now_v7().to_string()),
            text: input.text.clone(),
            attachments: input.attachments.iter().map(|attachment| attachment.meta.clone()).collect(),
        };
        if !self.emit(SessionEventKind::ItemAdded(message)).await {
            return false;
        }
        if !self.emit(SessionEventKind::StateChanged(SessionState::Running)).await {
            return false;
        }
        // The prompt runs in its own task so that cancels and permission answers are served while it runs.
        let (outcome_tx, outcome_rx) = oneshot::channel();
        let session = self.session.clone();
        tokio::spawn(async move {
            let result = session.prompt_input(input).await;
            let _ = outcome_tx.send(result);
        });
        self.turn = Some(outcome_rx);
        let _ = accepted.send(Ok(()));
        true
    }

    /// Ends a turn: forwards the updates still queued, then reports the end and returns to `Idle`.
    async fn finish_turn(&mut self, result: TurnResult) -> bool {
        match result {
            Ok(stop_reason) => {
                if !self.drain_ready().await {
                    return false;
                }
                self.pending.clear();
                self.awaiting = false;
                if !self.emit(SessionEventKind::TurnEnded { stop_reason }).await {
                    return false;
                }
                self.emit(SessionEventKind::StateChanged(SessionState::Idle)).await
            }
            // The agent is gone. Its `Exited` event, or the end of the event stream, ends the session.
            Err(ref error) if is_closed(error) => true,
            Err(error) => {
                self.pending.clear();
                self.awaiting = false;
                let notice = TranscriptItem::Notice { level: NoticeLevel::Error, text: error.to_string() };
                if !self.emit(SessionEventKind::ItemAdded(notice)).await {
                    return false;
                }
                self.emit(SessionEventKind::StateChanged(SessionState::Idle)).await
            }
        }
    }

    /// Forwards the agent events that are already queued. Returns whether the session continues.
    async fn drain_ready(&mut self) -> bool {
        while let Ok(event) = self.agent_events.try_recv() {
            if !self.handle_agent_event(event).await {
                return false;
            }
        }
        true
    }

    /// Handles one event from the ACP client. Returns whether the session continues.
    async fn handle_agent_event(&mut self, event: AcpEvent) -> bool {
        match event {
            AcpEvent::Exited { reason } => self.fail(reason).await,
            AcpEvent::Update(kind) => self.forward_update(kind).await,
        }
    }
}

/// Changes a control in a task of its own, so turns and answers are served meanwhile. Switching during a turn is
/// allowed; the snapshot (`ControlsChanged`) confirms it. Shared with the Hermes driver.
pub(crate) fn spawn_set_control(
    session: &AcpSession,
    control_id: String,
    value: ControlValue,
    reply: crate::Reply<()>,
) {
    let session = session.clone();
    tokio::spawn(async move {
        let result = session.set_control(&control_id, value).await.map_err(control_error);
        let _ = reply.send(result);
    });
}

/// Maps a failed control change: a refusal stays a refusal, a gone agent is `Closed`.
fn control_error(error: AcpError) -> DriverError {
    match error {
        AcpError::Rejected(reason) => DriverError::Rejected(reason),
        AcpError::Closed => DriverError::Closed,
        other => DriverError::Protocol(other.to_string()),
    }
}

/// Refuses an input the agent cannot take, before anything is emitted. Mirrors the checks of the ACP prompt builder.
fn check_input(input: &PromptInput, capabilities: &AgentCapabilities) -> Result<(), DriverError> {
    for attachment in &input.attachments {
        match attachment.meta.kind {
            AttachmentKind::Image if !capabilities.image_prompts => {
                return Err(DriverError::Unsupported("images".to_owned()));
            }
            AttachmentKind::Text | AttachmentKind::TerminalOutput
                if std::str::from_utf8(attachment.data.as_slice()).is_err() =>
            {
                return Err(DriverError::Unsupported("binary file".to_owned()));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Resolves with the turn's outcome, or stays pending forever when no turn runs (the select guard skips it then).
async fn turn_result(turn: &mut Option<TurnReceiver>) -> TurnResult {
    match turn {
        Some(receiver) => receiver.await.unwrap_or(Err(AcpError::Closed)),
        None => std::future::pending().await,
    }
}
