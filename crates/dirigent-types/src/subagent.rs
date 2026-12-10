//! Sub-agents: the tree of child agents a session started (Prime RLM children, Hermes delegations).

use serde::{Deserialize, Serialize};

/// Most sub-agents [`crate::SessionDetail`] keeps; beyond it the oldest finished entry is dropped first, never a
/// running one.
pub const SUBAGENT_LIMIT: usize = 512;

/// State of a sub-agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentStatus {
    /// Working.
    Running,
    /// Finished with an answer.
    Done,
    /// Finished with an error.
    Error,
    /// Cancelled.
    Cancelled,
    /// A status this build does not know.
    #[serde(other)]
    Other,
}

impl SubagentStatus {
    /// Whether the sub-agent has stopped working.
    #[must_use]
    pub fn is_finished(self) -> bool {
        !matches!(self, Self::Running)
    }
}

/// One sub-agent. The tree is built from `parent_id`; an entry whose parent is unknown sits at the root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentInfo {
    /// Identifier the agent gave it.
    pub id: String,
    /// The sub-agent that started it; `None` when the session itself did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// Display name.
    pub name: String,
    /// Short label (Prime's label).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The task it was given (Hermes' goal).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<String>,
    /// State.
    pub status: SubagentStatus,
    /// Model it runs on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Running time so far, or in total once finished, in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// Tool calls so far.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_count: Option<u32>,
    /// The tool it ran last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_tool: Option<String>,
    /// Start of its answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_preview: Option<String>,
    /// Its error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// It takes steering messages now (`SubagentAction::Steer`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub accepting_steer: bool,
    /// Handle to attach a read-only view to (Prime `activeSessionId`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle: Option<String>,
}

/// One message between the main agent and a sub-agent, as its own transcript line.
///
/// ACP has no typed sub-agent message update; agents that want Dirigent to show the
/// exchange send an agent message chunk whose `_meta.dirigent` is
/// `{kind: "subagent_message", subagentId, direction: "to_subagent"|"from_subagent", text}`.
/// Prime and Hermes report the same exchange through their own protocols.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentMessage {
    /// Sub-agent the message is about (its [`SubagentInfo::id`]).
    pub subagent_id: String,
    /// Which way the message goes.
    pub direction: SubagentDirection,
    /// Message text.
    pub text: String,
}

/// Which way a [`SubagentMessage`] goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentDirection {
    /// Main agent to sub-agent.
    ToSubagent,
    /// Sub-agent to main agent.
    FromSubagent,
}

/// What the user can do with a sub-agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SubagentAction {
    /// Send it a message while it works (Hermes `subagent.steer`); only when `accepting_steer`.
    Steer {
        /// The message.
        text: String,
    },
    /// Stop its work (Prime cancel, Hermes `subagent.interrupt`).
    Cancel,
    /// Remove it and its record (Prime delete).
    Delete,
}
