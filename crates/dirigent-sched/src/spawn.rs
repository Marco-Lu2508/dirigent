//! The seam between the delegation service and the server (CO3). `dirigent-sched` never creates sessions itself: the
//! server implements [`SessionSpawner`] on its session queue and hub (CO7), tests use a fake.
//!
//! Subscription contract: [`SessionSpawner::subscribe`] returns a bounded channel that carries the child's events
//! from the creation of the child session on, so an event emitted between `spawn` and `subscribe` is not lost. When
//! the channel is full the spawner drops chunk-like events (`AgentMessageChunk`, `ThoughtChunk`, tool updates) and
//! never a lifecycle event (`StateChanged`, `TurnEnded`, `Closed`, `Deleted`). It closes the channel when the child
//! session is gone.

use dirigent_types::{
    AgentRef, AskPolicy, Origin, QuestionId, QuestionResolution, SandboxPolicy, SessionEventKind, SessionId,
    TaskBudget,
};
use futures::future::BoxFuture;
use thiserror::Error;
use tokio::sync::mpsc;

use crate::error::OrchError;

/// Capacity a spawner should give the channel it returns from [`SessionSpawner::subscribe`].
pub const CHILD_EVENT_CAPACITY: usize = 256;

/// Why a session is stopped. The delegation outcome follows from it: `User` and `Halt` end as `stopped`, `Budget` as
/// `budget_exceeded`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// The user, or the parent session that created the delegation, asked for it.
    User,
    /// A budget limit was reached.
    Budget,
    /// The global halt was engaged.
    Halt,
}

/// What a session needs to be created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSpec {
    /// Who starts the session; for a delegation `Origin::Agent { session: parent, delegation: Some(id) }`.
    pub origin: Origin,
    /// The session that asked for this one.
    pub parent: SessionId,
    /// The agent to run.
    pub target: AgentRef,
    /// The first prompt of the session.
    pub prompt: String,
    /// Limits of the session.
    pub budget: TaskBudget,
    /// What happens when the session asks a question.
    pub ask: AskPolicy,
    /// Whether the session runs in the sandbox.
    pub sandbox: SandboxPolicy,
    /// Working directory; `None` inherits the parent's.
    pub cwd: Option<String>,
}

/// Why the sandbox refused a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SandboxFailure {
    /// `sandbox = required` and no container engine is available.
    Unavailable,
    /// The engine reported an error.
    Engine(String),
}

/// Why a session could not be created, stopped, subscribed or answered.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SpawnError {
    /// The sandbox refused the session.
    #[error("sandbox: {0:?}")]
    Sandbox(SandboxFailure),
    /// The session does not exist (any more).
    #[error("session not found")]
    NotFound,
    /// The agent or the session queue failed.
    #[error("spawn failed: {0}")]
    Failed(String),
}

impl SpawnError {
    /// A short machine-readable code for the audit log. Never contains engine text.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Sandbox(SandboxFailure::Unavailable) => "sandbox_unavailable",
            Self::Sandbox(SandboxFailure::Engine(_)) => "sandbox_engine",
            Self::NotFound => "session_not_found",
            Self::Failed(_) => "spawn_failed",
        }
    }
}

impl From<SpawnError> for OrchError {
    fn from(error: SpawnError) -> Self {
        match error {
            SpawnError::Sandbox(SandboxFailure::Unavailable) => Self::SandboxUnavailable,
            other => Self::Spawn(other.to_string()),
        }
    }
}

/// Creates, stops and observes sessions. Implemented by the server.
pub trait SessionSpawner: Send + Sync + 'static {
    /// Creates the session and requests its first turn. Returns as soon as the session exists; it does not wait for
    /// the first turn to finish.
    fn spawn(&self, spec: SessionSpec) -> BoxFuture<'_, Result<SessionId, SpawnError>>;

    /// Stops a session. Stopping a session that is already gone is not an error.
    fn stop(&self, id: SessionId, reason: StopReason) -> BoxFuture<'_, Result<(), SpawnError>>;

    /// The events of a session, see the module documentation for the contract.
    fn subscribe(&self, id: SessionId)
    -> BoxFuture<'_, Result<mpsc::Receiver<SessionEventKind>, SpawnError>>;

    /// Hands the answer of a question to a session (used by the task service, CO9).
    fn answer(
        &self,
        id: SessionId,
        request: QuestionId,
        resolution: QuestionResolution,
    ) -> BoxFuture<'_, Result<(), SpawnError>>;
}
