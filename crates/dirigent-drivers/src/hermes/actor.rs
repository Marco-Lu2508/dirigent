//! The per-session actor of a Hermes viewer: turns commands and [`AcpEvent`]s into the driver event contract and adds
//! what Hermes has beyond plain ACP: steering through `/steer`, sub-agent tracking and a close that waits for the
//! cancelled turn.

use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use dirigent_acp::{AcpError, AcpEvent, AcpSession};
use dirigent_hermes::HermesInstance;
use dirigent_hermes::gateway::SubagentRow;
use dirigent_types::transcript::{NoticeLevel, TranscriptItem};
use dirigent_types::{MessageId, PermissionRequestId, SessionEventKind, SessionState, SteerMode, StopReason};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Interval, MissedTickBehavior};
use uuid::Uuid;

use super::subagents::{self, Poller, Tracker};
use crate::ask::{AskDialog, AskSettings};
use crate::{DriverError, Reply, SessionCommand};

mod clarify;
mod close;
mod dialog;
mod steer;

/// Outcome of one prompt turn as reported by the ACP client.
type TurnResult = Result<StopReason, AcpError>;

/// Receives the outcome of the running turn.
type TurnReceiver = oneshot::Receiver<TurnResult>;

/// How the session starts: what the first events say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Start {
    /// A new Hermes session.
    Fresh,
    /// An earlier Hermes session was loaded; its history arrives first.
    Restored,
    /// A resume was asked for but Hermes could not load the session, so the context is new.
    RestoreFailed,
}

/// A `/steer` message that Hermes has not answered yet.
struct PendingSteer {
    reply: Option<Reply<SteerMode>>,
    /// The turn had ended when Hermes took the message, so Hermes runs it as a turn of its own.
    as_turn: bool,
}

/// The actor of one session. Runs as its own task until the session ends, which closes the event channel.
pub(super) struct Actor {
    session: AcpSession,
    agent_events: mpsc::Receiver<AcpEvent>,
    commands: mpsc::Receiver<SessionCommand>,
    events: mpsc::Sender<SessionEventKind>,
    instance: Arc<HermesInstance>,
    turn: Option<TurnReceiver>,
    pending: HashSet<PermissionRequestId>,
    awaiting: bool,
    steer: Option<PendingSteer>,
    steer_done: (mpsc::Sender<TurnResult>, mpsc::Receiver<TurnResult>),
    tracker: Tracker,
    running: watch::Sender<bool>,
    polled: mpsc::Receiver<Vec<SubagentRow>>,
    _poller: Poller,
    /// Question dialogs registered by `AskDialog`, each for the next clarify permission request (first in, first
    /// out). Hermes' permission request ids are made by the ACP client, so a dialog cannot name its request.
    dialogs: VecDeque<AskDialog>,
    /// The dialog that waits for the user, with the permission request it answers.
    dialog: Option<dialog::ActiveDialog>,
    /// Permission requests the actor answered for a dialog; their `PermissionResolved` is not forwarded.
    answered: HashSet<PermissionRequestId>,
    /// The state is `AwaitingInput` because of a dialog.
    awaiting_input: bool,
    ask: AskSettings,
    /// Checks the dialog timeout against `ask.clock`.
    ask_tick: Interval,
}

impl Actor {
    /// Creates the actor for an initialised session. The caller spawns [`Actor::run`].
    pub(super) fn new(
        session: AcpSession,
        agent_events: mpsc::Receiver<AcpEvent>,
        commands: mpsc::Receiver<SessionCommand>,
        events: mpsc::Sender<SessionEventKind>,
        instance: Arc<HermesInstance>,
        ask: AskSettings,
    ) -> Self {
        let (running, active) = watch::channel(false);
        let (poll_task, polled) =
            subagents::spawn_poller(instance.clone(), session.agent_session_id().to_owned(), active);
        let mut ask_tick = tokio::time::interval(Duration::from_millis(ask.poll_ms.max(1)));
        ask_tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        Self {
            session,
            agent_events,
            commands,
            events,
            instance,
            turn: None,
            pending: HashSet::new(),
            awaiting: false,
            steer: None,
            steer_done: mpsc::channel(4),
            tracker: Tracker::default(),
            running,
            polled,
            _poller: poll_task,
            dialogs: VecDeque::new(),
            dialog: None,
            answered: HashSet::new(),
            awaiting_input: false,
            ask,
            ask_tick,
        }
    }

    /// Reports the start (replayed history and the resume notice first), then serves commands and agent events until
    /// the session ends: closed, failed, or all handles dropped.
    pub(super) async fn run(mut self, start: Start) {
        if !self.emit(SessionEventKind::StateChanged(SessionState::Starting)).await
            || !self.announce(start).await
        {
            return;
        }
        loop {
            self.running.send_replace(self.turn.is_some() || self.steer.as_ref().is_some_and(|s| s.as_turn));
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
                },
                Some(result) = self.steer_done.1.recv() => self.finish_steer(result).await,
                _ = self.ask_tick.tick(), if self.dialog.is_some() => self.check_dialog_timeout().await,
                Some(rows) = self.polled.recv() => match self.tracker.update(&rows) {
                    Some(update) => self.emit(update).await,
                    None => true,
                },
            };
            if !keep_going {
                return;
            }
        }
    }

    /// The events between `Starting` and the first command: replayed history, the resume notice and `Idle`.
    async fn announce(&mut self, start: Start) -> bool {
        if start != Start::Fresh && !self.forward_replay().await {
            return false;
        }
        let notice = match start {
            Start::Fresh => None,
            Start::Restored => Some((NoticeLevel::Info, "Hermes restored the session.")),
            Start::RestoreFailed => Some((
                NoticeLevel::Warning,
                "Hermes could not restore the session; it starts with a fresh context.",
            )),
        };
        if let Some((level, text)) = notice
            && !self
                .emit(SessionEventKind::ItemAdded(TranscriptItem::Notice { level, text: text.to_owned() }))
                .await
        {
            return false;
        }
        // The pickers are known before the session is usable (event contract: before `Idle`).
        if let Some(controls) = self.session.controls()
            && !self.emit(SessionEventKind::ControlsChanged(controls)).await
        {
            return false;
        }
        self.emit(SessionEventKind::StateChanged(SessionState::Idle)).await
    }

    /// Handles one command. Returns whether the session continues.
    async fn handle_command(&mut self, command: SessionCommand) -> bool {
        match command {
            SessionCommand::Prompt { text, accepted } => self.start_turn(text, accepted).await,
            SessionCommand::PromptWith { input, accepted } => {
                if input.attachments.is_empty() && input.context.is_none() {
                    self.start_turn(input.text, accepted).await
                } else {
                    let _ = accepted.send(Err(DriverError::Unsupported("attachments".to_owned())));
                    true
                }
            }
            SessionCommand::Cancel { reply } => {
                // Honest ack as in the generic ACP driver: success only with a turn (or steer) to cancel.
                let result = if self.turn.is_some() || self.steer.as_ref().is_some_and(|s| s.as_turn) {
                    self.session.cancel().await.map_err(crate::acp::actor::cancel_error)
                } else {
                    Err(DriverError::NoActiveTurn)
                };
                let _ = reply.send(result);
                true
            }
            SessionCommand::AnswerPermission { request_id, option_id, reply } => {
                let result = self
                    .session
                    .answer_permission(&request_id, option_id)
                    .map_err(crate::acp::actor::permission_error);
                let _ = reply.send(result);
                true
            }
            SessionCommand::Close => {
                self.close().await;
                false
            }
            SessionCommand::Steer { input, reply } => self.start_steer(input, reply).await,
            SessionCommand::Subagent { subagent_id, action, reply } => {
                let task = subagents::act(
                    self.instance.clone(),
                    self.session.agent_session_id().to_owned(),
                    subagent_id,
                    action,
                );
                tokio::spawn(async move {
                    let _ = reply.send(task.await);
                });
                true
            }
            // Hermes 0.23.3 answers `session/set_config_option` for its `model`, `reasoning_effort` and
            // `edit_approval_policy` options: the same path as the plain ACP driver.
            SessionCommand::SetControl { control_id, value, reply } => {
                crate::acp::actor::spawn_set_control(&self.session, control_id, value, reply);
                true
            }
            // Hermes asks its clarify questions as permission requests (no `elicitation/create`). A registered dialog
            // turns the next one into a question item; without a dialog the request stays a permission request
            // (answered with `AnswerPermission`) and `AnswerQuestion` stays `Unsupported` (see `dialog.rs`).
            SessionCommand::AskDialog { request_id, questions } => {
                self.register_dialog(request_id, questions);
                true
            }
            SessionCommand::AnswerQuestion { request_id, answer, reply } => {
                let (result, keep_going) = self.answer_question(&request_id, answer).await;
                let _ = reply.send(result);
                keep_going
            }
            command @ (SessionCommand::Compact { .. }
            | SessionCommand::Extension { .. }
            | SessionCommand::Healthcheck { .. }
            | SessionCommand::Export { .. }) => {
                let what = command.name();
                command.refuse(DriverError::Unsupported(what.to_owned()));
                true
            }
        }
    }

    /// Starts a turn if none is running, or answers `Busy`.
    async fn start_turn(&mut self, text: String, accepted: oneshot::Sender<Result<(), DriverError>>) -> bool {
        if self.turn.is_some() || self.steer.as_ref().is_some_and(|s| s.as_turn) {
            let _ = accepted.send(Err(DriverError::Busy));
            return true;
        }
        let message = TranscriptItem::UserMessage {
            id: MessageId::new(Uuid::now_v7().to_string()),
            text: text.clone(),
            attachments: Vec::new(),
        };
        if !self.emit(SessionEventKind::ItemAdded(message)).await
            || !self.emit(SessionEventKind::StateChanged(SessionState::Running)).await
        {
            return false;
        }
        let (outcome_tx, outcome_rx) = oneshot::channel();
        let session = self.session.clone();
        tokio::spawn(async move {
            let _ = outcome_tx.send(session.prompt(text).await);
        });
        self.turn = Some(outcome_rx);
        let _ = accepted.send(Ok(()));
        true
    }
}

/// Resolves with the turn's outcome, or stays pending forever when no turn runs (the select guard skips it then).
async fn turn_result(turn: &mut Option<TurnReceiver>) -> TurnResult {
    match turn {
        Some(receiver) => receiver.await.unwrap_or(Err(AcpError::Closed)),
        None => std::future::pending().await,
    }
}
