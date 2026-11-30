//! Sessions: one conversation with one agent.

use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, MessageId, ProjectId, SessionId};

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
    /// A turn is blocked on the user's answer to a question ([`crate::QuestionRequest`]).
    AwaitingInput,
    /// The agent failed; the session cannot continue without a restart.
    Failed {
        /// What went wrong, for display.
        reason: String,
    },
    /// The session was closed.
    Closed,
}

impl SessionState {
    /// True while the agent is working on a turn, including while it waits for a permission or question answer.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        matches!(self, Self::Running | Self::AwaitingPermission | Self::AwaitingInput)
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

/// Summary of a session for lists and headers. Stays small (about 250 bytes); per-session detail that only the
/// open session needs is in [`crate::SessionDetail`].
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
    /// The project the session was created in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    /// When the session was archived; `None` while it is active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at_ms: Option<i64>,
    /// The session this one was forked from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked_from: Option<ForkOrigin>,
    /// The last finished piece of work, for the activity view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<ActivityMark>,
    /// The agent's own id for this session (ACP `sessionId`, Prime session id, Hermes session id), once the
    /// driver reported it. History, resume and admin pages link through it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_session_id: Option<String>,
    /// The agent profile the session runs under (Hermes `-p <profile>`, Codex `--profile`); `None` is the
    /// agent's default profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

/// Where a fork starts relative to its anchor message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForkKind {
    /// The fork holds the source up to and including the anchor agent reply ("Fork from here").
    AfterReply,
    /// The fork holds the source before the anchor user message, whose text prefills the composer ("Edit from
    /// here").
    BeforeMessage,
}

/// The session a fork was made from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForkOrigin {
    /// The source session.
    pub session_id: SessionId,
    /// The source's title when the fork was made.
    pub title: String,
    /// The anchor message in the source.
    pub anchor: MessageId,
    /// Which side of the anchor the fork took.
    pub kind: ForkKind,
}

/// How a piece of work ended, for the activity view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityOutcome {
    /// The turn finished.
    Finished,
    /// The user cancelled it.
    Cancelled,
    /// It ended in an error, or the agent failed.
    Failed,
}

/// The last finished piece of work of a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityMark {
    /// When it ended, milliseconds since the Unix epoch.
    pub at_ms: i64,
    /// How it ended.
    pub outcome: ActivityOutcome,
    /// True until the user clears it from the activity view.
    pub unhandled: bool,
}

/// Who set a session's title. Later sources win over earlier ones; a user rename is final.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TitleSource {
    /// The agent's name, set at creation.
    #[default]
    Default,
    /// Derived from the first prompt.
    Auto,
    /// Reported by the agent.
    Agent,
    /// Set by the user.
    User,
}

impl TitleSource {
    /// Whether a title from `new` may replace a title from `self`: a user title always may, and otherwise only
    /// a source of the same or a higher rank may replace a non-user title.
    #[must_use]
    pub fn accepts(self, new: Self) -> bool {
        new == Self::User || (self != Self::User && new.rank() >= self.rank())
    }

    fn rank(self) -> u8 {
        match self {
            Self::Default => 0,
            Self::Auto => 1,
            Self::Agent => 2,
            Self::User => 3,
        }
    }
}

/// What a driver needs to find a session in the agent again: reported with `SessionEventKind::AgentBound`,
/// stored by the server, and handed back as `StartSession::resume` to resume or re-attach.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentBinding {
    /// The agent's own session id (ACP `sessionId`, Prime `sessionId`, Hermes session id).
    pub agent_session_id: String,
    /// A live handle to attach to, when it differs from the session id (Prime `activeSessionId`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle: Option<String>,
    /// The file the agent keeps the session in, for resuming after the agent forgot the live session (Prime
    /// `sessionFile`, a saved-session path).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_path: Option<String>,
    /// An opaque resume cursor for catching up after a reconnect (Prime generation and sequence).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

impl AgentBinding {
    /// A binding that holds only the agent's session id.
    pub fn new(agent_session_id: impl Into<String>) -> Self {
        Self { agent_session_id: agent_session_id.into(), ..Self::default() }
    }
}
