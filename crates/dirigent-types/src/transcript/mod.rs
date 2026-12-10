//! Transcripts: the ordered items of a conversation, and the reducer that builds them from events.

use serde::{Deserialize, Serialize};

use crate::attachment::AttachmentMeta;
use crate::event::{SessionEventKind, ToolCallUpdate};
use crate::ids::{MessageId, QuestionId};
use crate::session::StopReason;

mod extra;
mod items;
#[cfg(test)]
mod tests;

pub use extra::{
    Compaction, CompactionReason, CompactionStatus, QuestionKind, QuestionOption, QuestionRequest,
    QuestionResolution,
};
pub use items::{
    NoticeLevel, PermissionOption, PermissionOptionKind, PermissionRequest, PermissionResolution, PlanEntry,
    PlanEntryPriority, PlanEntryStatus, ToolCall, ToolCallStatus, ToolContent, ToolKind, ToolLocation,
};

/// Text of the notice [`Transcript::apply`] appends after a [`SessionEventKind::TranscriptReplaced`], so a reader
/// sees that the transcript was re-synchronised with the agent.
pub const TRANSCRIPT_RESYNC_NOTICE: &str =
    "Transcript re-synchronised with the agent; earlier items may differ.";

/// One item of a transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TranscriptItem {
    /// A prompt the user sent, or a message steered into a running turn.
    UserMessage {
        /// Message identifier.
        id: MessageId,
        /// Prompt text.
        text: String,
        /// Files sent with it.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<AttachmentMeta>,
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
    /// A context compaction.
    Compaction(Compaction),
    /// A row the agent itself produced that is neither a reply nor a tool call: a slash-command echo or result,
    /// a goal context, an autonomy status. Distinct from [`TranscriptItem::Notice`], which is Dirigent's own.
    AgentNote {
        /// The agent's name for the kind of row (for example `goal_context`); the UI collapses known kinds.
        kind: String,
        /// Text.
        text: String,
    },
    /// A question from the agent that waits for the user's answer.
    Question(QuestionRequest),
    /// An item kind this build does not know, read from data a newer build wrote. Never produced; the reducer
    /// drops it and the UI renders nothing.
    #[serde(other)]
    Unknown,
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

    /// Applies one event. Session-level events (state, title, lifecycle) and session metadata (usage, controls,
    /// queue and the other events [`crate::SessionDetail::apply`] folds) leave the transcript unchanged.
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
            SessionEventKind::QuestionResolved { id, resolution } => self.resolve_question(id, resolution),
            SessionEventKind::TurnEnded { stop_reason } => {
                self.items.push(TranscriptItem::TurnEnded { stop_reason: stop_reason.clone() });
            }
            SessionEventKind::TranscriptReplaced { items } => {
                // The stored events stay as they were; only the derived transcript is replaced by the snapshot.
                self.items.clear();
                for item in items {
                    self.add_item(item.clone());
                }
                self.items.push(TranscriptItem::Notice {
                    level: NoticeLevel::Info,
                    text: TRANSCRIPT_RESYNC_NOTICE.to_owned(),
                });
            }
            SessionEventKind::Created(_)
            | SessionEventKind::StateChanged(_)
            | SessionEventKind::TitleChanged(_)
            | SessionEventKind::Closed
            | SessionEventKind::AgentBound(_)
            | SessionEventKind::CapabilitiesChanged(_)
            | SessionEventKind::CommandsChanged(_)
            | SessionEventKind::UsageUpdated(_)
            | SessionEventKind::ControlsChanged(_)
            | SessionEventKind::QueueChanged(_)
            | SessionEventKind::ArchivedChanged { .. }
            | SessionEventKind::ActivityChanged(_)
            | SessionEventKind::Deleted
            | SessionEventKind::SubagentsUpdated { .. }
            | SessionEventKind::SubagentMessage(_)
            | SessionEventKind::GoalUpdated(_)
            | SessionEventKind::AutonomyUpdated(_)
            | SessionEventKind::RefinementUpdated(_)
            | SessionEventKind::HeartbeatUpdated(_) => {}
        }
    }

    fn add_item(&mut self, item: TranscriptItem) {
        // A repeated tool call, permission request, compaction or question with a known id replaces the earlier
        // one in place.
        let existing = match &item {
            TranscriptItem::ToolCall(call) => self
                .items
                .iter()
                .position(|other| matches!(other, TranscriptItem::ToolCall(known) if known.id == call.id)),
            TranscriptItem::PermissionRequest(request) => self.items.iter().position(
                |other| matches!(other, TranscriptItem::PermissionRequest(known) if known.id == request.id),
            ),
            TranscriptItem::Compaction(compaction) => self.items.iter().position(
                |other| matches!(other, TranscriptItem::Compaction(known) if known.id == compaction.id),
            ),
            TranscriptItem::Question(question) => self.items.iter().position(
                |other| matches!(other, TranscriptItem::Question(known) if known.id == question.id),
            ),
            TranscriptItem::Unknown => return,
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

    fn resolve_question(&mut self, id: &QuestionId, resolution: &QuestionResolution) {
        if let Some(question) = self.items.iter_mut().rev().find_map(|item| match item {
            TranscriptItem::Question(question) if &question.id == id => Some(question),
            _ => None,
        }) {
            question.resolution = Some(resolution.clone());
        }
    }
}
