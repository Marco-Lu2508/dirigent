//! Transcripts: the ordered items of a conversation, and the reducer that builds them from events.

use serde::{Deserialize, Serialize};

use crate::event::{SessionEventKind, ToolCallUpdate};
use crate::ids::{MessageId, PermissionRequestId, ToolCallId};
use crate::session::StopReason;

/// What a tool call does. Mirrors ACP's tool kinds; the UI picks icons from it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    /// Reads files or data.
    Read,
    /// Modifies files.
    Edit,
    /// Deletes files.
    Delete,
    /// Moves or renames files.
    Move,
    /// Searches.
    Search,
    /// Runs commands or code.
    Execute,
    /// Internal reasoning or planning.
    Think,
    /// Fetches external data.
    Fetch,
    /// Switches the agent's mode.
    SwitchMode,
    /// Anything else.
    #[default]
    Other,
}

/// Progress of a tool call.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCallStatus {
    /// Announced, not started (for example waiting for permission).
    #[default]
    Pending,
    /// Running.
    InProgress,
    /// Finished successfully.
    Completed,
    /// Finished with an error.
    Failed,
}

/// Content a tool call produced or shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolContent {
    /// Plain or Markdown text.
    Text {
        /// The text.
        text: String,
    },
    /// A file change.
    Diff {
        /// Path of the changed file.
        path: String,
        /// Content before the change; `None` for a new file.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        old_text: Option<String>,
        /// Content after the change.
        new_text: String,
    },
    /// Output of a terminal the agent created.
    Terminal {
        /// The terminal's identifier.
        terminal_id: String,
    },
}

/// A file location a tool call touches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolLocation {
    /// File path.
    pub path: String,
    /// Optional 1-based line number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

/// A tool call as shown in the transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    /// Identifier reported by the agent.
    pub id: ToolCallId,
    /// Human-readable title.
    pub title: String,
    /// Kind of tool.
    pub kind: ToolKind,
    /// Progress.
    pub status: ToolCallStatus,
    /// Produced content.
    #[serde(default)]
    pub content: Vec<ToolContent>,
    /// Files involved.
    #[serde(default)]
    pub locations: Vec<ToolLocation>,
    /// Raw input the agent passed to the tool, if it shared it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<serde_json::Value>,
}

impl ToolCall {
    fn apply_update(&mut self, update: &ToolCallUpdate) {
        if let Some(title) = &update.title {
            title.clone_into(&mut self.title);
        }
        if let Some(kind) = update.kind {
            self.kind = kind;
        }
        if let Some(status) = update.status {
            self.status = status;
        }
        // ACP semantics: a content or locations collection in an update replaces the previous one.
        if let Some(content) = &update.content {
            content.clone_into(&mut self.content);
        }
        if let Some(locations) = &update.locations {
            locations.clone_into(&mut self.locations);
        }
        if let Some(raw_input) = &update.raw_input {
            self.raw_input = Some(raw_input.clone());
        }
    }
}

/// Priority of a plan entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanEntryPriority {
    /// High priority.
    High,
    /// Medium priority.
    Medium,
    /// Low priority.
    Low,
}

/// Status of a plan entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanEntryStatus {
    /// Not started.
    Pending,
    /// Being worked on.
    InProgress,
    /// Done.
    Completed,
}

/// One step of the agent's plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanEntry {
    /// What the step does.
    pub content: String,
    /// Its priority.
    pub priority: PlanEntryPriority,
    /// Its status.
    pub status: PlanEntryStatus,
}

/// Kind of a permission option, so the UI can colour allow and reject choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionOptionKind {
    /// Allow this once.
    AllowOnce,
    /// Allow from now on.
    AllowAlways,
    /// Reject this once.
    RejectOnce,
    /// Reject from now on.
    RejectAlways,
}

/// One choice offered in a permission request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionOption {
    /// Identifier sent back when the user picks it.
    pub id: String,
    /// Label.
    pub name: String,
    /// Allow or reject, once or always.
    pub kind: PermissionOptionKind,
}

/// How a permission request was answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum PermissionResolution {
    /// The user picked an option.
    Selected {
        /// The chosen option.
        option_id: String,
    },
    /// The request was cancelled (turn cancelled or dialog dismissed).
    Cancelled,
}

/// A permission request from the agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionRequest {
    /// Identifier used to answer it.
    pub id: PermissionRequestId,
    /// The tool call it is about, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<ToolCallId>,
    /// What the agent wants to do.
    pub title: String,
    /// The choices.
    pub options: Vec<PermissionOption>,
    /// The answer, once given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<PermissionResolution>,
}

/// Severity of a notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeLevel {
    /// Informational.
    Info,
    /// Something the user should look at.
    Warning,
    /// An error.
    Error,
}

/// One item of a transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TranscriptItem {
    /// A prompt the user sent.
    UserMessage {
        /// Message identifier.
        id: MessageId,
        /// Prompt text.
        text: String,
    },
    /// Text the agent wrote.
    AgentMessage {
        /// Message identifier.
        id: MessageId,
        /// Accumulated text.
        text: String,
    },
    /// The agent's visible reasoning.
    Thought {
        /// Message identifier.
        id: MessageId,
        /// Accumulated text.
        text: String,
    },
    /// A tool call.
    ToolCall(ToolCall),
    /// The agent's current plan.
    Plan {
        /// Plan steps.
        entries: Vec<PlanEntry>,
    },
    /// A permission request.
    PermissionRequest(PermissionRequest),
    /// End of a turn.
    TurnEnded {
        /// Why it ended.
        stop_reason: StopReason,
    },
    /// A notice from Dirigent itself (for example an agent crash).
    Notice {
        /// Severity.
        level: NoticeLevel,
        /// Text.
        text: String,
    },
}

/// The ordered items of one session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transcript {
    /// Items in display order.
    pub items: Vec<TranscriptItem>,
}

impl Transcript {
    /// An empty transcript.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies one event. Session-level events (state, title, lifecycle) leave the transcript unchanged.
    pub fn apply(&mut self, event: &SessionEventKind) {
        match event {
            SessionEventKind::ItemAdded(item) => self.add_item(item.clone()),
            SessionEventKind::AgentMessageChunk { id, text } => self.append_text(id, text, false),
            SessionEventKind::ThoughtChunk { id, text } => self.append_text(id, text, true),
            SessionEventKind::ToolCallUpdated(update) => self.update_tool_call(update),
            SessionEventKind::PlanUpdated { entries } => self.update_plan(entries),
            SessionEventKind::PermissionResolved { id, resolution } => {
                if let Some(request) = self.items.iter_mut().rev().find_map(|item| match item {
                    TranscriptItem::PermissionRequest(request) if &request.id == id => Some(request),
                    _ => None,
                }) {
                    request.resolution = Some(resolution.clone());
                }
            }
            SessionEventKind::TurnEnded { stop_reason } => {
                self.items.push(TranscriptItem::TurnEnded { stop_reason: stop_reason.clone() });
            }
            SessionEventKind::Created(_)
            | SessionEventKind::StateChanged(_)
            | SessionEventKind::TitleChanged(_)
            | SessionEventKind::Closed => {}
        }
    }

    fn add_item(&mut self, item: TranscriptItem) {
        // A repeated tool call or permission request with a known id replaces the earlier one.
        let existing = match &item {
            TranscriptItem::ToolCall(call) => self
                .items
                .iter()
                .position(|other| matches!(other, TranscriptItem::ToolCall(known) if known.id == call.id)),
            TranscriptItem::PermissionRequest(request) => self.items.iter().position(
                |other| matches!(other, TranscriptItem::PermissionRequest(known) if known.id == request.id),
            ),
            _ => None,
        };
        match existing {
            Some(index) => self.items[index] = item,
            None => self.items.push(item),
        }
    }

    fn append_text(&mut self, id: &MessageId, text: &str, thought: bool) {
        let target = self.items.iter_mut().rev().find_map(|item| match item {
            TranscriptItem::AgentMessage { id: known, text } if !thought && known == id => Some(text),
            TranscriptItem::Thought { id: known, text } if thought && known == id => Some(text),
            _ => None,
        });
        match target {
            Some(existing) => existing.push_str(text),
            None if thought => {
                self.items.push(TranscriptItem::Thought { id: id.clone(), text: text.to_owned() });
            }
            None => self.items.push(TranscriptItem::AgentMessage { id: id.clone(), text: text.to_owned() }),
        }
    }

    fn update_tool_call(&mut self, update: &ToolCallUpdate) {
        if let Some(call) = self.items.iter_mut().rev().find_map(|item| match item {
            TranscriptItem::ToolCall(call) if call.id == update.id => Some(call),
            _ => None,
        }) {
            call.apply_update(update);
            return;
        }
        // An update for a call we never saw announced: show it rather than drop it.
        let mut call = ToolCall {
            id: update.id.clone(),
            title: update.title.clone().unwrap_or_else(|| "Tool call".to_owned()),
            kind: ToolKind::Other,
            status: ToolCallStatus::Pending,
            content: Vec::new(),
            locations: Vec::new(),
            raw_input: None,
        };
        call.apply_update(update);
        self.items.push(TranscriptItem::ToolCall(call));
    }

    fn update_plan(&mut self, entries: &[PlanEntry]) {
        // ACP sends the whole plan each time: replace the plan of the current turn, or start one.
        for item in self.items.iter_mut().rev() {
            match item {
                TranscriptItem::Plan { entries: current } => {
                    entries.clone_into(current);
                    return;
                }
                TranscriptItem::UserMessage { .. } => break,
                _ => {}
            }
        }
        self.items.push(TranscriptItem::Plan { entries: entries.to_vec() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::SessionEventKind as E;

    fn msg(id: &str) -> MessageId {
        MessageId::new(id)
    }

    #[test]
    fn chunks_append_to_the_message_with_the_same_id() {
        let mut t = Transcript::new();
        t.apply(&E::AgentMessageChunk { id: msg("m1"), text: "Hel".into() });
        t.apply(&E::AgentMessageChunk { id: msg("m1"), text: "lo".into() });
        t.apply(&E::ThoughtChunk { id: msg("t1"), text: "hmm".into() });
        t.apply(&E::AgentMessageChunk { id: msg("m2"), text: "next".into() });
        assert_eq!(t.items.len(), 3);
        assert_eq!(t.items[0], TranscriptItem::AgentMessage { id: msg("m1"), text: "Hello".into() });
        assert_eq!(t.items[1], TranscriptItem::Thought { id: msg("t1"), text: "hmm".into() });
        assert_eq!(t.items[2], TranscriptItem::AgentMessage { id: msg("m2"), text: "next".into() });
    }

    #[test]
    fn tool_call_updates_merge_and_unknown_updates_create_a_call() {
        let mut t = Transcript::new();
        t.apply(&E::ItemAdded(TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("c1"),
            title: "Read file".into(),
            kind: ToolKind::Read,
            status: ToolCallStatus::Pending,
            content: vec![],
            locations: vec![],
            raw_input: None,
        })));
        t.apply(&E::ToolCallUpdated(ToolCallUpdate {
            status: Some(ToolCallStatus::Completed),
            content: Some(vec![ToolContent::Text { text: "ok".into() }]),
            ..ToolCallUpdate::new("c1")
        }));
        t.apply(&E::ToolCallUpdated(ToolCallUpdate {
            status: Some(ToolCallStatus::InProgress),
            ..ToolCallUpdate::new("c2")
        }));
        let TranscriptItem::ToolCall(first) = &t.items[0] else { panic!("expected tool call") };
        assert_eq!(first.status, ToolCallStatus::Completed);
        assert_eq!(first.kind, ToolKind::Read);
        assert_eq!(first.content, vec![ToolContent::Text { text: "ok".into() }]);
        let TranscriptItem::ToolCall(second) = &t.items[1] else { panic!("expected tool call") };
        assert_eq!(second.id, ToolCallId::new("c2"));
        assert_eq!(second.status, ToolCallStatus::InProgress);
    }

    #[test]
    fn plan_is_replaced_within_a_turn_and_restarted_after_a_prompt() {
        let entry = |s: &str| PlanEntry {
            content: s.into(),
            priority: PlanEntryPriority::Medium,
            status: PlanEntryStatus::Pending,
        };
        let mut t = Transcript::new();
        t.apply(&E::PlanUpdated { entries: vec![entry("a")] });
        t.apply(&E::PlanUpdated { entries: vec![entry("a"), entry("b")] });
        assert_eq!(t.items.len(), 1);
        t.apply(&E::ItemAdded(TranscriptItem::UserMessage { id: msg("u2"), text: "again".into() }));
        t.apply(&E::PlanUpdated { entries: vec![entry("c")] });
        assert_eq!(t.items.len(), 3);
        assert_eq!(t.items[2], TranscriptItem::Plan { entries: vec![entry("c")] });
    }

    #[test]
    fn permission_resolution_is_recorded() {
        let mut t = Transcript::new();
        t.apply(&E::ItemAdded(TranscriptItem::PermissionRequest(PermissionRequest {
            id: PermissionRequestId::new("p1"),
            tool_call_id: None,
            title: "Run rm?".into(),
            options: vec![PermissionOption {
                id: "allow".into(),
                name: "Allow".into(),
                kind: PermissionOptionKind::AllowOnce,
            }],
            resolution: None,
        })));
        t.apply(&E::PermissionResolved {
            id: PermissionRequestId::new("p1"),
            resolution: PermissionResolution::Selected { option_id: "allow".into() },
        });
        let TranscriptItem::PermissionRequest(request) = &t.items[0] else { panic!("expected request") };
        assert_eq!(request.resolution, Some(PermissionResolution::Selected { option_id: "allow".into() }));
    }

    #[test]
    fn items_round_trip_through_json() {
        let item = TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("c1"),
            title: "Edit".into(),
            kind: ToolKind::Edit,
            status: ToolCallStatus::Completed,
            content: vec![ToolContent::Diff {
                path: "a.rs".into(),
                old_text: None,
                new_text: "fn a() {}".into(),
            }],
            locations: vec![ToolLocation { path: "a.rs".into(), line: Some(1) }],
            raw_input: Some(serde_json::json!({"path": "a.rs"})),
        });
        let json = serde_json::to_string(&item).unwrap();
        assert!(json.contains("\"type\":\"tool_call\""));
        let back: TranscriptItem = serde_json::from_str(&json).unwrap();
        assert_eq!(back, item);
    }
}
