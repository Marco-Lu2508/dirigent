//! A scripted `AgentDriver` that follows the event contract of `dirigent-drivers`. Tests use it instead of real agents.
//!
//! Prompt keywords (all additive; matched as substrings of the prompt text, see `mock_turn.rs` for the events):
//! - `long` waits 300 ms before it answers.
//! - `usage` emits `UsageUpdated{used: 4200, size: 10000}`; `usage0` emits `UsageUpdated{used: 0, size: 10000}`.
//! - `commands` emits `CommandsChanged([compact, review])`.
//! - `bound` emits `AgentBound` with the agent session id `bound-1`.
//! - `/compact` emits `Compaction InProgress`, `UsageUpdated{800/10000}`, `Compaction Completed` (summary `mock summary`).
//! - `title:<text>` emits `TitleChanged(<text>)`.
//! - `error` emits `ItemAdded(Notice Error)` then `StateChanged(Idle)`, without `TurnEnded`.
//! - `echo` answers `text=<..>;attachments=<name:mime:len,..>;context=<len|none>`.
//! - `permission` asks for a permission and waits for the answer; `slow` waits until cancelled; `vanish` ends the stream.
//!
//! Steering: `Steer` while a turn runs emits the steered user message and the chunk `steered: <text>`. With no turn it
//! answers `NoActiveTurn`; with `steer` capability off it answers `Unsupported`.
//! A start with `resume` emits a notice: `Info` if the builder set `restores(true)`, otherwise `Warning`.
//!
//! `hold_idle(gate)` keeps a started session in `Starting` (its command channel is already installed) until the test
//! notifies the gate.
//!
//! Only one turn runs at a time; another prompt meanwhile is refused with `Busy`.

use std::sync::{Arc, Mutex, PoisonError};

use dirigent_drivers::{AgentDriver, DriverError, SessionCommand, SessionHandle, StartSession};
use dirigent_types::{
    AgentCapabilities, AgentId, AgentInfo, AgentProtocol, NoticeLevel, PromptInput, SessionEventKind,
    SessionState, SteerMode, TranscriptItem,
};
use futures::future::BoxFuture;
use tokio::sync::{Notify, mpsc, oneshot};

use super::mock_turn::{self, TurnCommand};

/// A shared, append-only list of what a driver was asked to do. Clones share the same list.
#[derive(Debug, Clone)]
pub struct Recorder<T>(Arc<Mutex<Vec<T>>>);

impl<T: Clone> Recorder<T> {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(Vec::new())))
    }

    fn push(&self, item: T) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(item);
    }

    /// Everything recorded so far, oldest first.
    #[must_use]
    pub fn snapshot(&self) -> Vec<T> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

/// The capabilities a mock has unless the builder changes them: cancel only.
fn default_capabilities() -> AgentCapabilities {
    AgentCapabilities { cancel: true, ..AgentCapabilities::default() }
}

/// Scripted agent driver. Build one with [`MockDriver::new`] or [`MockDriver::builder`].
#[derive(Debug, Clone)]
pub struct MockDriver {
    id: String,
    info: AgentInfo,
    capabilities: AgentCapabilities,
    restores: bool,
    agent_session_ids: bool,
    idle_gate: Option<Arc<Notify>>,
    starts: Recorder<StartSession>,
    prompts: Recorder<PromptInput>,
}

/// Configures a [`MockDriver`] before it is shared.
#[derive(Debug, Clone)]
pub struct MockBuilder {
    id: String,
    available: bool,
    capabilities: AgentCapabilities,
    restores: bool,
    agent_session_ids: bool,
    idle_gate: Option<Arc<Notify>>,
}

impl MockBuilder {
    /// Whether the agent is reported as available. Defaults to `true`.
    #[must_use]
    pub fn available(mut self, available: bool) -> Self {
        self.available = available;
        self
    }

    /// The capabilities every session of this agent reports.
    #[must_use]
    pub fn capabilities(mut self, capabilities: AgentCapabilities) -> Self {
        self.capabilities = capabilities;
        self
    }

    /// Whether a resumed start restores the agent's session (a `resume` start then gives an `Info` notice).
    #[must_use]
    pub fn restores(mut self, restores: bool) -> Self {
        self.restores = restores;
        self
    }

    /// Whether sessions report an agent session id (`mock-<agent id>`).
    #[must_use]
    pub fn agent_session_ids(mut self, enabled: bool) -> Self {
        self.agent_session_ids = enabled;
        self
    }

    /// Keeps every started session in `Starting` until the test calls `notify_one` on `gate`.
    #[must_use]
    pub fn hold_idle(mut self, gate: Arc<Notify>) -> Self {
        self.idle_gate = Some(gate);
        self
    }

    /// Finishes the driver.
    #[must_use]
    pub fn build(self) -> MockDriver {
        MockDriver {
            info: AgentInfo {
                id: AgentId::new(self.id.clone()),
                name: format!("Mock {}", self.id),
                protocol: AgentProtocol::Acp,
                available: self.available,
                description: None,
                runtime: None,
            },
            id: self.id,
            capabilities: self.capabilities,
            restores: self.restores,
            agent_session_ids: self.agent_session_ids,
            idle_gate: self.idle_gate,
            starts: Recorder::new(),
            prompts: Recorder::new(),
        }
    }
}

impl MockDriver {
    /// A mock agent with the given id and availability and the default capabilities.
    #[must_use]
    pub fn new(id: &str, available: bool) -> Self {
        Self::builder(id).available(available).build()
    }

    /// A builder for a mock agent with the given id.
    #[must_use]
    pub fn builder(id: &str) -> MockBuilder {
        MockBuilder {
            id: id.to_owned(),
            available: true,
            capabilities: default_capabilities(),
            restores: false,
            agent_session_ids: false,
            idle_gate: None,
        }
    }

    /// The driver as the trait object the server takes.
    #[must_use]
    pub fn arc(self) -> Arc<dyn AgentDriver> {
        Arc::new(self)
    }

    /// Every `StartSession` this driver received. Take the handle before [`MockDriver::arc`].
    #[must_use]
    pub fn starts(&self) -> Recorder<StartSession> {
        self.starts.clone()
    }

    /// Every prompt this driver received, with or without attachments. Take the handle before [`MockDriver::arc`].
    #[must_use]
    pub fn prompts(&self) -> Recorder<PromptInput> {
        self.prompts.clone()
    }
}

impl AgentDriver for MockDriver {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn start_session(&self, params: StartSession) -> BoxFuture<'_, Result<SessionHandle, DriverError>> {
        self.starts.push(params.clone());
        let notice = params
            .resume
            .as_ref()
            .map(|_| if self.restores { NoticeLevel::Info } else { NoticeLevel::Warning });
        let agent_session_id = self.agent_session_ids.then(|| format!("mock-{}", self.id));
        let setup = Setup {
            capabilities: self.capabilities,
            prompts: self.prompts.clone(),
            notice,
            idle_gate: self.idle_gate.clone(),
        };
        let capabilities = self.capabilities;
        Box::pin(async move {
            let (cmd_tx, cmd_rx) = mpsc::channel(32);
            let (evt_tx, evt_rx) = mpsc::channel(256);
            tokio::spawn(run_actor(cmd_rx, evt_tx, setup));
            Ok(SessionHandle { capabilities, agent_session_id, commands: cmd_tx, events: evt_rx })
        })
    }
}

/// What one session's actor needs from its driver.
struct Setup {
    capabilities: AgentCapabilities,
    prompts: Recorder<PromptInput>,
    /// Level of the resume notice, if this session was started with `resume`.
    notice: Option<NoticeLevel>,
    /// When set, the actor stays in `Starting` until this is notified.
    idle_gate: Option<Arc<Notify>>,
}

/// The session actor: one per session. It starts in `Starting`, moves to `Idle`, and runs at most one turn.
async fn run_actor(
    mut cmds: mpsc::Receiver<SessionCommand>,
    events: mpsc::Sender<SessionEventKind>,
    setup: Setup,
) {
    let _ = events.send(SessionEventKind::StateChanged(SessionState::Starting)).await;
    if let Some(level) = setup.notice {
        let text = format!("mock resumed with {level:?}");
        let _ = events.send(SessionEventKind::ItemAdded(TranscriptItem::Notice { level, text })).await;
    }
    if let Some(gate) = &setup.idle_gate {
        gate.notified().await;
    }
    let _ = events.send(SessionEventKind::StateChanged(SessionState::Idle)).await;
    let (done_tx, mut done_rx) = mpsc::channel::<bool>(1);
    let mut turn: Option<mpsc::Sender<TurnCommand>> = None;

    loop {
        tokio::select! {
            cmd = cmds.recv() => {
                let Some(cmd) = cmd else { break };
                match cmd {
                    SessionCommand::Prompt { text, accepted } => {
                        begin_turn(PromptInput::text(text), accepted, &mut turn, &events, &done_tx, &setup.prompts);
                    }
                    SessionCommand::PromptWith { input, accepted } => {
                        begin_turn(input, accepted, &mut turn, &events, &done_tx, &setup.prompts);
                    }
                    SessionCommand::Steer { input, reply } => {
                        let result = if !setup.capabilities.steer {
                            Err(DriverError::Unsupported("steering".to_owned()))
                        } else if turn.is_none() {
                            Err(DriverError::NoActiveTurn)
                        } else {
                            mock_turn::steer(&events, input).await;
                            Ok(SteerMode::Steered)
                        };
                        let _ = reply.send(result);
                    }
                    SessionCommand::Cancel { reply } => {
                        // Honest ack like the real drivers: Ok only with a turn to cancel.
                        let result = if let Some(tx) = &turn {
                            let _ = tx.send(TurnCommand::Cancel).await;
                            Ok(())
                        } else {
                            Err(DriverError::NoActiveTurn)
                        };
                        let _ = reply.send(result);
                    }
                    SessionCommand::AnswerPermission { request_id, option_id, reply } => {
                        // Without a turn nothing can be pending; with one, the turn task owns the
                        // pending id and answers through `reply` (unknown id -> UnknownPermission).
                        if let Some(tx) = &turn {
                            let _ = tx.send(TurnCommand::Answer(request_id, option_id, reply)).await;
                        } else {
                            let _ = reply.send(Err(DriverError::UnknownPermission(request_id.to_string())));
                        }
                    }
                    SessionCommand::Close => {
                        let _ = events.send(SessionEventKind::StateChanged(SessionState::Closed)).await;
                        let _ = events.send(SessionEventKind::Closed).await;
                        break;
                    }
                    // The mock implements the P0 commands, prompts with attachments, and steering.
                    other => {
                        let what = other.name();
                        other.refuse(DriverError::Unsupported(what.to_owned()));
                    }
                }
            }
            Some(vanished) = done_rx.recv() => {
                if vanished {
                    // The agent died: drop the event sender so the server sees the stream end.
                    break;
                }
                turn = None;
            }
        }
    }
}

/// Records a prompt, then starts its turn, or refuses it with `Busy` while another turn runs.
fn begin_turn(
    input: PromptInput,
    accepted: oneshot::Sender<Result<(), DriverError>>,
    turn: &mut Option<mpsc::Sender<TurnCommand>>,
    events: &mpsc::Sender<SessionEventKind>,
    done_tx: &mpsc::Sender<bool>,
    prompts: &Recorder<PromptInput>,
) {
    prompts.push(input.clone());
    if turn.is_some() {
        let _ = accepted.send(Err(DriverError::Busy));
        return;
    }
    let _ = accepted.send(Ok(()));
    let (tx, rx) = mpsc::channel(8);
    *turn = Some(tx);
    tokio::spawn(mock_turn::play_turn(input, events.clone(), rx, done_tx.clone()));
}
