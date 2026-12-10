//! Events that change sessions. The server broadcasts them; [`crate::Transcript::apply`] folds the transcript
//! events and [`crate::SessionDetail::apply`] the session metadata.

use serde::{Deserialize, Serialize};

use crate::agent::AgentCapabilities;
use crate::context::{AgentCommandInfo, ContextUsage};
use crate::controls::SessionControls;
use crate::extras::{AutonomyInfo, GoalInfo, RefinementInfo};
use crate::ids::{MessageId, PermissionRequestId, QuestionId, SessionId, ToolCallId};
use crate::queue::QueueState;
use crate::schedule::ScheduledJob;
use crate::session::{ActivityMark, AgentBinding, SessionInfo, SessionState, StopReason};
use crate::subagent::{SubagentInfo, SubagentMessage};
use crate::transcript::{
    PermissionResolution, PlanEntry, QuestionResolution, ToolCallStatus, ToolContent, ToolKind, ToolLocation,
    TranscriptItem,
};

/// An event for one session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionEvent {
    /// The session it belongs to.
    pub session_id: SessionId,
    /// What happened.
    pub kind: SessionEventKind,
}

/// What happened in a session. JSON: `{"type": "<snake_case name>", "data": <payload>}`; unit variants carry no
/// `data`. Variants are only ever added, so stored event logs keep decoding.
// `Created` carries a SessionInfo by value; boxing it would change the public field type.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum SessionEventKind {
    /// A session was created.
    Created(SessionInfo),
    /// The session's lifecycle state changed.
    StateChanged(SessionState),
    /// The session was renamed.
    TitleChanged(String),
    /// A complete item was added (user message, tool call, permission request, notice, compaction, question).
    /// An item with the id of a known tool call, permission request, compaction or question replaces it.
    ItemAdded(TranscriptItem),
    /// A piece of agent text; appended to the agent message with the same id.
    AgentMessageChunk {
        /// Message the chunk belongs to.
        id: MessageId,
        /// The chunk.
        text: String,
    },
    /// A piece of visible reasoning; appended to the thought with the same id.
    ThoughtChunk {
        /// Thought the chunk belongs to.
        id: MessageId,
        /// The chunk.
        text: String,
    },
    /// A tool call changed.
    ToolCallUpdated(ToolCallUpdate),
    /// The agent replaced its plan.
    PlanUpdated {
        /// The full new plan.
        entries: Vec<PlanEntry>,
    },
    /// A permission request was answered or cancelled.
    PermissionResolved {
        /// The request.
        id: PermissionRequestId,
        /// The answer.
        resolution: PermissionResolution,
    },
    /// A turn ended.
    TurnEnded {
        /// Why.
        stop_reason: StopReason,
    },
    /// The session was closed.
    Closed,
    /// A question was answered, declined or cancelled.
    QuestionResolved {
        /// The question.
        id: QuestionId,
        /// The answer.
        resolution: QuestionResolution,
    },
    /// The driver could not catch up with the agent incrementally and re-read the whole conversation. Appended
    /// like any event (stored events are never rewritten); the reducer replaces the derived transcript by
    /// `items` and appends [`crate::transcript::TRANSCRIPT_RESYNC_NOTICE`].
    TranscriptReplaced {
        /// The conversation as the agent holds it now.
        items: Vec<TranscriptItem>,
    },
    /// The driver bound the session to the agent's own session, or the binding changed. The server stores the
    /// latest binding and passes it back as `StartSession::resume`.
    AgentBound(AgentBinding),
    /// What the session supports changed (known after initialisation, or after a resume).
    CapabilitiesChanged(AgentCapabilities),
    /// The agent's slash commands changed.
    CommandsChanged(Vec<AgentCommandInfo>),
    /// The agent reported context usage. Updates with `used == 0` or `size == 0` and no turn counts are dropped.
    UsageUpdated(ContextUsage),
    /// The agent's model, reasoning, mode and other pickers changed. Emitted only when the snapshot differs.
    ControlsChanged(SessionControls),
    /// The session's message queue changed (server-side).
    QueueChanged(QueueState),
    /// The session was archived (`Some`) or restored (`None`) (server-side).
    ArchivedChanged {
        /// When it was archived.
        archived_at_ms: Option<i64>,
    },
    /// The session's activity mark changed (server-side).
    ActivityChanged(ActivityMark),
    /// The session was deleted permanently (server-side); clients drop it.
    Deleted,
    /// A message between the main agent and one of its sub-agents (ACP `_meta.dirigent`
    /// `subagent_message` extension, else the agent's own protocol). Own transcript line:
    /// never merged into the main agent's text.
    SubagentMessage(SubagentMessage),
    /// The sub-agent tree changed: entries in `changed` are inserted or replace the entry with the same id,
    /// ids in `removed` go. With `resync`, `changed` is the complete list and everything else goes.
    SubagentsUpdated {
        /// New or changed sub-agents.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        changed: Vec<SubagentInfo>,
        /// Ids of removed sub-agents.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        removed: Vec<String>,
        /// `changed` is the whole tree.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        resync: bool,
    },
    /// The session's goal changed; `None` when it was cleared.
    GoalUpdated(Option<GoalInfo>),
    /// The agent's autonomy settings or counters changed.
    AutonomyUpdated(AutonomyInfo),
    /// A refinement of the agent's instructions progressed.
    RefinementUpdated(RefinementInfo),
    /// The session's own heartbeat changed; `None` when it has none.
    HeartbeatUpdated(Option<ScheduledJob>),
}

impl SessionEventKind {
    /// Whether the server appends this event to the session's event log. `false` for session metadata: it is
    /// broadcast with its own sequence number, and its latest state lives in the session row, so a client that
    /// reloads reads it from [`crate::SessionInfo`] or [`crate::SessionDetail`] instead of replaying it.
    #[must_use]
    pub fn persists_in_log(&self) -> bool {
        match self {
            Self::Created(_)
            | Self::StateChanged(_)
            | Self::TitleChanged(_)
            | Self::ItemAdded(_)
            | Self::AgentMessageChunk { .. }
            | Self::ThoughtChunk { .. }
            | Self::ToolCallUpdated(_)
            | Self::PlanUpdated { .. }
            | Self::PermissionResolved { .. }
            | Self::TurnEnded { .. }
            | Self::Closed
            | Self::QuestionResolved { .. }
            | Self::SubagentMessage(_)
            | Self::TranscriptReplaced { .. } => true,
            Self::AgentBound(_)
            | Self::CapabilitiesChanged(_)
            | Self::CommandsChanged(_)
            | Self::UsageUpdated(_)
            | Self::ControlsChanged(_)
            | Self::QueueChanged(_)
            | Self::ArchivedChanged { .. }
            | Self::ActivityChanged(_)
            | Self::Deleted
            | Self::SubagentsUpdated { .. }
            | Self::GoalUpdated(_)
            | Self::AutonomyUpdated(_)
            | Self::RefinementUpdated(_)
            | Self::HeartbeatUpdated(_) => false,
        }
    }
}

/// A partial change to a tool call. Fields that are `None` stay as they were.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallUpdate {
    /// The tool call.
    pub id: ToolCallId,
    /// New title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// New kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ToolKind>,
    /// New status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ToolCallStatus>,
    /// Replacement content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Vec<ToolContent>>,
    /// Replacement locations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locations: Option<Vec<ToolLocation>>,
    /// Raw tool input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<serde_json::Value>,
}

impl ToolCallUpdate {
    /// An update that changes nothing yet; set the fields that changed.
    pub fn new(id: impl Into<ToolCallId>) -> Self {
        Self {
            id: id.into(),
            title: None,
            kind: None,
            status: None,
            content: None,
            locations: None,
            raw_input: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_use_adjacent_tags() {
        let event = SessionEvent {
            session_id: SessionId::new("s1"),
            kind: SessionEventKind::StateChanged(SessionState::Idle),
        };
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"session_id": "s1", "kind": {"type": "state_changed", "data": {"state": "idle"}}})
        );
        let back: SessionEvent = serde_json::from_value(json).unwrap();
        assert_eq!(back, event);
    }

    #[test]
    fn unit_variants_serialize_without_data() {
        let json = serde_json::to_value(SessionEventKind::Closed).unwrap();
        assert_eq!(json, serde_json::json!({"type": "closed"}));
        let json = serde_json::to_value(SessionEventKind::Deleted).unwrap();
        assert_eq!(json, serde_json::json!({"type": "deleted"}));
    }
}
