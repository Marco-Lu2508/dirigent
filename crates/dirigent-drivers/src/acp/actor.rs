//! The per-session actor: owns one [`AcpSession`] and turns its commands and events into the driver event contract.

use std::collections::HashSet;

use dirigent_acp::{AcpError, AcpEvent, AcpSession};
use dirigent_types::transcript::{NoticeLevel, TranscriptItem};
use dirigent_types::{
    AgentCapabilities, AttachmentKind, ControlValue, MessageId, PermissionRequestId, PromptInput,
    SessionEventKind, SessionState, SteerMode, StopReason,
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
    /// A side prompt next to the running turn (Steer), answered on its own channel. Its
    /// result ends the steer, not the turn: `finish_turn` only fires for the turn receiver.
    steer: Option<(TurnReceiver, crate::Reply<SteerMode>)>,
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
        Self {
            session,
            agent_events,
            commands,
            events,
            turn: None,
            steer: None,
            pending: HashSet::new(),
            awaiting: false,
        }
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
                result = turn_result_opt(&mut self.steer), if self.steer.is_some() => {
                    let (_, reply) = self.steer.take().unwrap_or_else(unreachable_steer);
                    Self::finish_steer(result, reply)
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
            SessionCommand::Cancel { reply } => {
                // Honest ack: success only when a turn was really cancelled. Without one the caller learns
                // `NoActiveTurn` instead of a false 200; a delivery failure keeps its real error.
                let result = if self.turn.is_none() {
                    Err(DriverError::NoActiveTurn)
                } else {
                    self.session.cancel().await.map_err(cancel_error)
                };
                let _ = reply.send(result);
                true
            }
            SessionCommand::AnswerPermission { request_id, option_id, reply } => {
                // Honest ack: an unknown id (or an option that was not offered) answers
                // `UnknownPermission`, so the caller can say 404 instead of pretending the answer landed.
                let result = self.session.answer_permission(&request_id, option_id).map_err(permission_error);
                let _ = reply.send(result);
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
            SessionCommand::Steer { input, reply } => self.start_steer(input, reply).await,
            SessionCommand::Healthcheck { reply } => {
                let session = self.session.clone();
                tokio::spawn(async move {
                    let result = session.healthcheck().await.map_err(healthcheck_error);
                    let _ = reply.send(result);
                });
                true
            }
            // Compaction and questions arrive with the P1 ACP tasks (CV-03,
            // CV-04, CV-07, AGT-03, H4); until then the caller learns that this driver does not support them.
            command @ (SessionCommand::Compact { .. }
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

    /// Sends the message next to the running turn as a side prompt (ACP `session/prompt`
    /// without the turn bookkeeping, like the Hermes driver's `/steer`). Without a
    /// running turn the caller gets `NoActiveTurn` and sends a prompt instead; a second
    /// steer while one is in flight is `Busy`. Attachments are not supported in a steer.
    async fn start_steer(&mut self, input: PromptInput, reply: crate::Reply<SteerMode>) -> bool {
        if self.turn.is_none() {
            let _ = reply.send(Err(DriverError::NoActiveTurn));
            return true;
        }
        if !input.attachments.is_empty() {
            let _ = reply.send(Err(DriverError::Unsupported("attachments in a steering message".to_owned())));
            return true;
        }
        if self.steer.is_some() {
            let _ = reply.send(Err(DriverError::Busy));
            return true;
        }
        let message = TranscriptItem::UserMessage {
            id: MessageId::new(Uuid::now_v7().to_string()),
            text: input.text.clone(),
            attachments: Vec::new(),
        };
        if !self.emit(SessionEventKind::ItemAdded(message)).await {
            return false;
        }
        let (outcome_tx, outcome_rx) = oneshot::channel();
        let session = self.session.clone();
        let text = input.text;
        tokio::spawn(async move {
            let result = session.side_prompt(text).await;
            let _ = outcome_tx.send(result);
        });
        self.steer = Some((outcome_rx, reply));
        true
    }

    /// Ends a steer: forwards the side prompt's outcome to its caller. The running turn
    /// is not affected; its own receiver ends it later through `finish_turn`.
    fn finish_steer(result: TurnResult, reply: crate::Reply<SteerMode>) -> bool {
        let outcome = match result {
            Ok(_) => Ok(SteerMode::Steered),
            Err(error) => Err(steer_error(error)),
        };
        let _ = reply.send(outcome);
        true
    }

    /// Ends a turn: forwards the updates still queued, then reports the end and returns to `Idle`.
    ///
    /// The drain is the turn-end barrier: the ACP prompt task acknowledges its forwarder flush before it
    /// answers, so everything the turn emitted — final chunks and `PermissionResolved` alike — is already
    /// in `agent_events` here and is forwarded before `TurnEnded`/`Idle`. The error path drains too: what
    /// the agent managed to say before failing belongs before the `Idle`, never after it.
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
                if !self.drain_ready().await {
                    return false;
                }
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

/// Maps a failed cancel delivery: a gone agent is `Closed`, anything else a protocol error. Shared with
/// the Hermes driver, whose sessions are ACP sessions too.
pub(crate) fn cancel_error(error: AcpError) -> DriverError {
    match error {
        AcpError::Closed => DriverError::Closed,
        other => DriverError::Protocol(other.to_string()),
    }
}

/// Maps a rejected permission answer: an unknown id (or unoffered option) stays unknown so the caller can
/// answer 404; a gone agent is `Closed`. Shared with the Hermes driver, whose sessions are ACP sessions too.
pub(crate) fn permission_error(error: AcpError) -> DriverError {
    match error {
        AcpError::UnknownPermission(why) => DriverError::UnknownPermission(why),
        AcpError::Closed => DriverError::Closed,
        other => DriverError::Protocol(other.to_string()),
    }
}

/// Maps the outcome of a health probe: an agent that answered with an error is not
/// pingable (a valid, honest answer), a gone agent is `Closed`.
fn healthcheck_error(error: AcpError) -> DriverError {
    match error {
        AcpError::UnknownCommand(_) => DriverError::Unsupported("healthcheck".to_owned()),
        AcpError::Closed => DriverError::Closed,
        other => DriverError::Protocol(other.to_string()),
    }
}

/// Maps a failed side prompt: the agent refused the steer message.
fn steer_error(error: AcpError) -> DriverError {
    match error {
        AcpError::Closed => DriverError::Closed,
        other => DriverError::Protocol(other.to_string()),
    }
}

/// The steer slot the select arm just proved present; only the reply is needed there.
// INVARIANT: the arm only runs while `self.steer.is_some()`, and nothing else takes it.
fn unreachable_steer() -> (TurnReceiver, crate::Reply<SteerMode>) {
    unreachable!("steer slot present by the select guard")
}

/// Resolves with the steer outcome, or stays pending forever when no steer runs (the
/// select guard skips it then).
async fn turn_result_opt(steer: &mut Option<(TurnReceiver, crate::Reply<SteerMode>)>) -> TurnResult {
    match steer {
        Some((receiver, _)) => receiver.await.unwrap_or(Err(AcpError::Closed)),
        None => std::future::pending().await,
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
