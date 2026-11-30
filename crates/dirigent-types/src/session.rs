//! Sessions: one conversation with one agent.

use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, SessionId};

/// Lifecycle state of a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SessionState {
    /// The agent process is starting or initialising.
    Starting,
    /// Ready for a prompt.
    Idle,
    /// A turn is running.
    Running,
    /// A turn is blocked on a permission answer from the user.
    AwaitingPermission,
    /// The agent failed; the session cannot continue without a restart.
    Failed {
        /// What went wrong, for display.
        reason: String,
    },
    /// The session was closed.
    Closed,
}

impl SessionState {
    /// True while the agent is working on a turn (including while it waits for a permission answer).
    #[must_use]
    pub fn is_busy(&self) -> bool {
        matches!(self, Self::Running | Self::AwaitingPermission)
    }
}

/// Why a turn ended. Mirrors ACP's stop reasons.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    /// The agent finished its answer.
    EndTurn,
    /// The model hit its output token limit.
    MaxTokens,
    /// The agent hit its limit of model requests for one turn.
    MaxTurnRequests,
    /// The model refused.
    Refusal,
    /// The user cancelled the turn.
    Cancelled,
    /// Anything else the agent reported.
    Other(String),
}

/// Summary of a session for lists and headers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    /// Session identifier.
    pub id: SessionId,
    /// The agent this session runs on.
    pub agent_id: AgentId,
    /// Display title; starts as the agent name and may be renamed.
    pub title: String,
    /// Working directory of the agent process.
    pub cwd: String,
    /// Current lifecycle state.
    pub state: SessionState,
    /// Creation time, milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// Last change, milliseconds since the Unix epoch.
    pub updated_at_ms: i64,
}
