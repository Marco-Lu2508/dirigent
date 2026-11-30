//! Events that change sessions. The server broadcasts them; [`crate::Transcript::apply`] folds them.

use serde::{Deserialize, Serialize};

use crate::ids::{MessageId, PermissionRequestId, SessionId, ToolCallId};
use crate::session::{SessionInfo, SessionState, StopReason};
use crate::transcript::{
    PermissionResolution, PlanEntry, ToolCallStatus, ToolContent, ToolKind, ToolLocation, TranscriptItem,
};

/// An event for one session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionEvent {
    /// The session it belongs to.
    pub session_id: SessionId,
    /// What happened.
    pub kind: SessionEventKind,
}

/// What happened in a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum SessionEventKind {
    /// A session was created.
    Created(SessionInfo),
    /// The session's lifecycle state changed.
    StateChanged(SessionState),
    /// The session was renamed.
    TitleChanged(String),
    /// A complete item was added (user message, tool call, permission request, notice).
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
    }
}
