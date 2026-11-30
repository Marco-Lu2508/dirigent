//! Translation of ACP session updates into Dirigent session events.

use agent_client_protocol::v1::schema::{
    AgentCapabilities as AcpCapabilities, ContentBlock, ContentChunk, Plan, PlanEntry as AcpPlanEntry,
    PlanEntryPriority as AcpPriority, PlanEntryStatus as AcpStatus, SessionUpdate,
    StopReason as AcpStopReason,
};
use dirigent_types::AgentCapabilities;
use dirigent_types::{
    MessageId, PlanEntry, PlanEntryPriority, PlanEntryStatus, SessionEventKind, StopReason,
};
use uuid::Uuid;

use crate::tool_map;

/// Which kind of chunk the previous update was, with the id it used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChunkKind {
    Message,
    Thought,
}

/// Assigns message ids to text chunks and translates session updates.
#[derive(Debug, Default)]
pub(crate) struct Mapper {
    last: Option<(ChunkKind, MessageId)>,
}

impl Mapper {
    /// Forgets the previous chunk so the next text chunk starts a new message.
    pub(crate) fn reset(&mut self) {
        self.last = None;
    }

    /// Translates one update into zero or more events, in order.
    pub(crate) fn map_update(&mut self, update: SessionUpdate) -> Vec<SessionEventKind> {
        match update {
            SessionUpdate::AgentMessageChunk(chunk) => self.chunk(ChunkKind::Message, chunk),
            SessionUpdate::AgentThoughtChunk(chunk) => self.chunk(ChunkKind::Thought, chunk),
            SessionUpdate::ToolCall(call) => {
                self.reset();
                vec![SessionEventKind::ItemAdded(dirigent_types::TranscriptItem::ToolCall(
                    tool_map::tool_call(call),
                ))]
            }
            SessionUpdate::ToolCallUpdate(update) => {
                self.reset();
                vec![SessionEventKind::ToolCallUpdated(tool_map::tool_call_update(update))]
            }
            SessionUpdate::Plan(plan) => {
                self.reset();
                vec![SessionEventKind::PlanUpdated { entries: plan_entries(plan) }]
            }
            other => {
                tracing::debug!(update = ?other, "ignoring session update in P0");
                Vec::new()
            }
        }
    }

    /// Maps a text chunk; a chunk directly following one of the same kind reuses its message id.
    fn chunk(&mut self, kind: ChunkKind, chunk: ContentChunk) -> Vec<SessionEventKind> {
        let ContentBlock::Text(text) = chunk.content else {
            tracing::debug!(?kind, "ignoring non-text content chunk in P0");
            return Vec::new();
        };
        let id = match &self.last {
            Some((previous, id)) if *previous == kind => id.clone(),
            _ => MessageId::new(Uuid::now_v7().to_string()),
        };
        self.last = Some((kind, id.clone()));
        let text = text.text;
        vec![match kind {
            ChunkKind::Message => SessionEventKind::AgentMessageChunk { id, text },
            ChunkKind::Thought => SessionEventKind::ThoughtChunk { id, text },
        }]
    }
}

/// Maps the entries of an ACP plan.
fn plan_entries(plan: Plan) -> Vec<PlanEntry> {
    plan.entries.into_iter().map(plan_entry).collect()
}

fn plan_entry(entry: AcpPlanEntry) -> PlanEntry {
    PlanEntry {
        content: entry.content,
        priority: match entry.priority {
            AcpPriority::High => PlanEntryPriority::High,
            AcpPriority::Low => PlanEntryPriority::Low,
            _ => PlanEntryPriority::Medium,
        },
        status: match entry.status {
            AcpStatus::InProgress => PlanEntryStatus::InProgress,
            AcpStatus::Completed => PlanEntryStatus::Completed,
            _ => PlanEntryStatus::Pending,
        },
    }
}

/// Maps an ACP stop reason one to one; unknown values become `StopReason::Other`.
pub(crate) fn stop_reason(reason: AcpStopReason) -> StopReason {
    match reason {
        AcpStopReason::EndTurn => StopReason::EndTurn,
        AcpStopReason::MaxTokens => StopReason::MaxTokens,
        AcpStopReason::MaxTurnRequests => StopReason::MaxTurnRequests,
        AcpStopReason::Refusal => StopReason::Refusal,
        AcpStopReason::Cancelled => StopReason::Cancelled,
        other => StopReason::Other(format!("{other:?}")),
    }
}

/// Maps the capabilities the agent reported in its initialize response.
pub(crate) fn capabilities(caps: &AcpCapabilities) -> AgentCapabilities {
    AgentCapabilities {
        load_session: caps.load_session,
        image_prompts: caps.prompt_capabilities.image,
        embedded_context: caps.prompt_capabilities.embedded_context,
        // session/cancel is part of ACP v1 baseline, so every agent supports it.
        cancel: true,
        set_model: false,
        steer: false,
        // The P1 flags stay off until the driver implements them.
        ..AgentCapabilities::default()
    }
}
