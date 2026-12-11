//! Agent drivers: the one interface the server uses to run any agent.
//!
//! A driver starts a session and hands back a [`SessionHandle`]: a command channel into the session and an event
//! channel out of it. Each session is an actor that owns its agent process, so a crash or a slow agent never blocks
//! another session, and drivers whose protocol libraries need a single-threaded runtime can run on their own thread.
//!
//! Event contract every driver follows:
//! 1. `StateChanged(Starting)` first, then `StateChanged(Idle)` once the agent accepts prompts, or
//!    `StateChanged(Failed { .. })` if it never does. A driver that re-attaches to a session already working emits
//!    `StateChanged(Running)` instead of `Idle`.
//! 2. On [`SessionCommand::Prompt`]: `ItemAdded(UserMessage)`, `StateChanged(Running)`, then the agent's
//!    updates (`AgentMessageChunk`, `ThoughtChunk`, `ItemAdded(ToolCall)`, `ToolCallUpdated`, `PlanUpdated`,
//!    `ItemAdded(PermissionRequest)` together with `StateChanged(AwaitingPermission)`), and finally
//!    `TurnEnded` followed by `StateChanged(Idle)`. Queued agent events are drained before `TurnEnded`.
//! 3. If the agent process dies: `ItemAdded(Notice { level: Error, .. })` and `StateChanged(Failed { .. })`;
//!    the event channel then closes.
//! 4. On [`SessionCommand::Close`]: the agent process is terminated, `StateChanged(Closed)` and `Closed` are sent,
//!    and the event channel closes.
//! 5. On [`SessionCommand::Steer`] while a turn runs: `ItemAdded(UserMessage)` while the state stays `Running`,
//!    and `Ok(SteerMode::Steered)`. Without a running turn: `Err(DriverError::NoActiveTurn)` (the server then
//!    sends a prompt), or `Ok(SteerMode::SentAsPrompt)` followed by the events of item 2 when the agent itself ran
//!    the message as a new turn. Drivers without `capabilities.steer` answer `Unsupported`.
//! 6. A start with [`StartSession::resume`] emits exactly one notice before `Idle`: `Info` when the agent restored
//!    the session, `Warning` when it starts with a fresh context. Replayed history arrives before that notice.
//! 7. Session metadata (`AgentBound`, `CapabilitiesChanged`, `CommandsChanged`, `UsageUpdated`, `ControlsChanged`,
//!    `TitleChanged`, `SubagentsUpdated`, `GoalUpdated`, `AutonomyUpdated`, `RefinementUpdated`,
//!    `HeartbeatUpdated`) never changes the state and is emitted only when it changed.
//! 8. A question: `ItemAdded(Question)` together with `StateChanged(AwaitingInput)`; after the answer
//!    `QuestionResolved` and `StateChanged(Running)`.
//! 9. A compaction: `ItemAdded(Compaction { status: InProgress })`, later `ItemAdded` with the same id and the
//!    final status. [`SessionCommand::Cancel`] aborts a running compaction too.
//! 10. `TranscriptReplaced` only when the driver cannot catch up with the agent incrementally (re-attach without
//!     overlap); never to rewrite what it already reported.

pub mod acp;
pub mod ask;
pub mod capabilities;
mod command;
mod error;
pub mod hermes;
pub mod mcp;
pub mod prime;
pub mod primecortex;
mod request;
pub mod sandbox;
pub mod skills;

use std::path::PathBuf;

use dirigent_types::{AgentBinding, AgentCapabilities, AgentEvent, AgentInfo, SessionEventKind};
use futures::future::BoxFuture;
use tokio::sync::{broadcast, mpsc};

pub use command::{Reply, SessionCommand};
pub use error::DriverError;
pub use request::{AgentRequest, AgentResponse};

/// Parameters for a new session.
#[derive(Debug, Clone, Default)]
pub struct StartSession {
    /// Working directory of the agent process. Must exist.
    pub cwd: PathBuf,
    /// Extra environment variables for the agent process.
    pub env: Vec<(String, String)>,
    /// Resume or re-attach to this session of the agent instead of starting a fresh one (event contract item 6).
    pub resume: Option<AgentBinding>,
    /// Agent profile to run under; `None` is the agent's default profile. Drivers without profiles ignore it.
    pub profile: Option<String>,
    /// The sandbox choice the session was created (or resumed/forked) with: `Some(true)` container,
    /// `Some(false)` host, `None` follows the server settings. The directory resolves it when it builds the
    /// driver (attach wrapper or plain); drivers that start their own process may read it to know where the
    /// agent runs. Recorded by test doubles so resume/fork can be checked to re-apply the stored choice.
    pub sandbox: Option<bool>,
}

impl StartSession {
    /// A fresh session in `cwd` with no extra environment.
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self { cwd: cwd.into(), ..Self::default() }
    }
}

/// A running session.
#[derive(Debug)]
pub struct SessionHandle {
    /// What the agent supports, known after initialisation.
    pub capabilities: AgentCapabilities,
    /// The agent's own id for the session, when the driver knows it at start (ACP `sessionId`). Later changes
    /// arrive as `SessionEventKind::AgentBound`.
    pub agent_session_id: Option<String>,
    /// Commands into the session.
    pub commands: mpsc::Sender<SessionCommand>,
    /// Events out of the session, in order. Closes when the session ends.
    pub events: mpsc::Receiver<SessionEventKind>,
}

/// A way to run one kind of agent. Methods beyond `info` and `start_session` have defaults, so a driver
/// implements only what its agent supports.
pub trait AgentDriver: Send + Sync + 'static {
    /// The agent as configured.
    fn info(&self) -> &AgentInfo;

    /// Starts the agent process and initialises a session, or resumes one when `params.resume` is set.
    fn start_session(&self, params: StartSession) -> BoxFuture<'_, Result<SessionHandle, DriverError>>;

    /// Events of the agent's long-lived service (roster, schedules, status), for drivers that have one. The
    /// server subscribes once and forwards them as `GlobalEvent::Agent`. Default: none.
    fn agent_events(&self) -> Option<broadcast::Receiver<AgentEvent>> {
        None
    }

    /// Serves a request about agent-owned state (`/api/v1/admin/*`). `profile` names the agent profile;
    /// `None` is the default one. Default: [`DriverError::Unsupported`].
    fn agent_request(
        &self,
        profile: Option<String>,
        request: AgentRequest,
    ) -> BoxFuture<'_, Result<AgentResponse, DriverError>> {
        let _ = profile;
        let what = request.feature_name();
        Box::pin(async move { Err(DriverError::Unsupported(what.to_owned())) })
    }
}

#[cfg(test)]
mod tests;
