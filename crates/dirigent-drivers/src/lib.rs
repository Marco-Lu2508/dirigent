//! Agent drivers: the one interface the server uses to run any agent.
//!
//! A driver starts a session and hands back a [`SessionHandle`]: a command channel into the session and an event
//! channel out of it. Each session is an actor that owns its agent process, so a crash or a slow agent never blocks
//! another session, and drivers whose protocol libraries need a single-threaded runtime can run on their own thread.
//!
//! Event contract every driver follows:
//! 1. `StateChanged(Starting)` first, then `StateChanged(Idle)` once the agent accepts prompts, or
//!    `StateChanged(Failed { .. })` if it never does.
//! 2. On [`SessionCommand::Prompt`]: `ItemAdded(UserMessage)`, `StateChanged(Running)`, then the agent's
//!    updates (`AgentMessageChunk`, `ThoughtChunk`, `ItemAdded(ToolCall)`, `ToolCallUpdated`, `PlanUpdated`,
//!    `ItemAdded(PermissionRequest)` together with `StateChanged(AwaitingPermission)`), and finally
//!    `TurnEnded` followed by `StateChanged(Idle)`.
//! 3. If the agent process dies: `ItemAdded(Notice { level: Error, .. })` and `StateChanged(Failed { .. })`;
//!    the event channel then closes.
//! 4. On [`SessionCommand::Close`]: the agent process is terminated, `StateChanged(Closed)` and `Closed` are sent,
//!    and the event channel closes.

pub mod acp;

use std::path::PathBuf;

use dirigent_types::{AgentCapabilities, AgentInfo, PermissionRequestId, SessionEventKind};
use futures::future::BoxFuture;
use tokio::sync::{mpsc, oneshot};

/// Parameters for a new session.
#[derive(Debug, Clone)]
pub struct StartSession {
    /// Working directory of the agent process. Must exist.
    pub cwd: PathBuf,
    /// Extra environment variables for the agent process.
    pub env: Vec<(String, String)>,
}

/// Commands into a running session.
#[derive(Debug)]
pub enum SessionCommand {
    /// Start a turn. `accepted` resolves once the prompt was handed to the agent, or with
    /// [`DriverError::Busy`] if a turn is already running. The turn's end arrives as a `TurnEnded` event.
    Prompt {
        /// Prompt text.
        text: String,
        /// Acceptance signal.
        accepted: oneshot::Sender<Result<(), DriverError>>,
    },
    /// Cancel the running turn, if any. Pending permission requests resolve as cancelled.
    Cancel,
    /// Answer a permission request; `option_id: None` cancels it.
    AnswerPermission {
        /// The request.
        request_id: PermissionRequestId,
        /// The chosen option.
        option_id: Option<String>,
    },
    /// Stop the agent and end the session.
    Close,
}

/// A running session.
#[derive(Debug)]
pub struct SessionHandle {
    /// What the agent supports, known after initialisation.
    pub capabilities: AgentCapabilities,
    /// Commands into the session.
    pub commands: mpsc::Sender<SessionCommand>,
    /// Events out of the session, in order. Closes when the session ends.
    pub events: mpsc::Receiver<SessionEventKind>,
}

/// A way to run one kind of agent.
pub trait AgentDriver: Send + Sync + 'static {
    /// The agent as configured.
    fn info(&self) -> &AgentInfo;

    /// Starts the agent process and initialises a session.
    fn start_session(&self, params: StartSession) -> BoxFuture<'_, Result<SessionHandle, DriverError>>;
}

/// Errors of drivers.
#[derive(Debug, thiserror::Error)]
pub enum DriverError {
    /// The agent's executable could not be found.
    #[error("agent executable not found: {0}")]
    NotFound(String),
    /// The agent process could not be started or initialised.
    #[error("agent failed to start: {0}")]
    Spawn(String),
    /// The agent violated its protocol.
    #[error("protocol error: {0}")]
    Protocol(String),
    /// The agent process exited.
    #[error("agent exited: {0}")]
    Exited(String),
    /// A turn is already running.
    #[error("a turn is already running")]
    Busy,
    /// The session is closed.
    #[error("session closed")]
    Closed,
}
