//! Translation of ACP session updates into Dirigent session events.

use std::collections::{HashMap, HashSet};

use agent_client_protocol::schema::MaybeUndefined;
use agent_client_protocol::v1::schema::{
    AgentCapabilities as AcpCapabilities, ContentBlock, ContentChunk, Meta, Plan, PlanEntry as AcpPlanEntry,
    PlanEntryPriority as AcpPriority, PlanEntryStatus as AcpStatus, SessionUpdate,
    StopReason as AcpStopReason,
};
use dirigent_types::AgentCapabilities;
use dirigent_types::{
    MessageId, NoticeLevel, PlanEntry, PlanEntryPriority, PlanEntryStatus, SessionEventKind, StopReason,
    TranscriptItem,
};
use uuid::Uuid;

use crate::tool_map;

/// Which kind of chunk the previous update was, with the id it used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ChunkKind {
    Message,
    Thought,
}

/// The chunk the previous update continued, for agents that send no `messageId`.
#[derive(Debug, Clone)]
struct Previous {
    kind: ChunkKind,
    id: MessageId,
}

/// Assigns message ids to text chunks and translates session updates.
///
/// A chunk with the agent's own `messageId` belongs to the message with that id for the rest of the turn, so a new
/// id starts a new item even when the kind did not change, and the thought and the text of one reply (same id,
/// different kind) stay two items. A chunk without one follows the original rule: it continues the directly
/// preceding chunk of the same kind.
#[derive(Debug, Default)]
pub(crate) struct Mapper {
    last: Option<Previous>,
    /// Dirigent ids of the messages the agent identified, by kind and the agent's id; cleared when the turn ends
    /// so that an agent that numbers its messages per turn does not merge messages of different turns.
    by_wire_id: HashMap<(ChunkKind, String), MessageId>,
    /// Agent message ids whose `_meta` notice was emitted already.
    noticed: HashSet<String>,
    /// Tool calls the agent announced or updated; never cleared, the cards stay in the transcript.
    known_tools: HashSet<String>,
}

impl Mapper {
    /// Forgets the previous chunk so the next text chunk starts a new message.
    pub(crate) fn reset(&mut self) {
        self.last = None;
        self.by_wire_id.clear();
        self.noticed.clear();
    }

    /// Records that the transcript has a card for the tool call `id`; true when it had none before.
    pub(crate) fn first_sight_of_tool(&mut self, id: &str) -> bool {
        self.known_tools.insert(id.to_owned())
    }

    /// Translates one update into zero or more events, in order.
    pub(crate) fn map_update(&mut self, update: SessionUpdate) -> Vec<SessionEventKind> {
        match update {
            SessionUpdate::AgentMessageChunk(chunk) => self.chunk(ChunkKind::Message, chunk),
            SessionUpdate::AgentThoughtChunk(chunk) => self.chunk(ChunkKind::Thought, chunk),
            SessionUpdate::UserMessageChunk(chunk) => self.user_chunk(chunk),
            SessionUpdate::ToolCall(call) => {
                self.reset_chunks();
                self.first_sight_of_tool(&call.tool_call_id.0);
                vec![SessionEventKind::ItemAdded(TranscriptItem::ToolCall(tool_map::tool_call(call)))]
            }
            SessionUpdate::ToolCallUpdate(update) => {
                self.reset_chunks();
                self.first_sight_of_tool(&update.tool_call_id.0);
                vec![SessionEventKind::ToolCallUpdated(tool_map::tool_call_update(update))]
            }
            SessionUpdate::Plan(plan) => {
                self.reset_chunks();
                vec![SessionEventKind::PlanUpdated { entries: plan_entries(plan) }]
            }
            SessionUpdate::SessionInfoUpdate(info) => match info.title {
                MaybeUndefined::Value(title) if !title.trim().is_empty() => {
                    vec![SessionEventKind::TitleChanged(title)]
                }
                _ => Vec::new(),
            },
            // Usage, commands, modes and config options need contract work (P3, P4); until then they are logged.
            other => {
                tracing::debug!(update = ?other, "ignoring session update that needs a later phase");
                Vec::new()
            }
        }
    }

    /// Ends the run of consecutive chunks without forgetting the agent's message ids (a tool call between two
    /// chunks of one message does not make them two messages when the agent says they are one).
    fn reset_chunks(&mut self) {
        self.last = None;
    }

    /// Maps a text chunk of the agent.
    fn chunk(&mut self, kind: ChunkKind, chunk: ContentChunk) -> Vec<SessionEventKind> {
        let ContentBlock::Text(text) = chunk.content else {
            tracing::debug!(?kind, "ignoring non-text content chunk");
            return Vec::new();
        };
        let wire = chunk.message_id.map(|id| id.0.to_string());
        let id = self.id_for(kind, wire.as_deref());
        let text = text.text;
        let chunk_event = match kind {
            ChunkKind::Message => SessionEventKind::AgentMessageChunk { id, text },
            ChunkKind::Thought => SessionEventKind::ThoughtChunk { id, text },
        };
        let mut events = Vec::new();
        if let (Some(wire), Some(flag)) = (&wire, hermes_flag(chunk.meta.as_ref(), "compactionSummary"))
            && flag
            && self.noticed.insert(wire.clone())
        {
            events.push(notice(NoticeLevel::Info, COMPACTION_NOTICE));
        }
        events.push(chunk_event);
        events
    }

    /// The Dirigent id for a chunk of `kind` with the agent's id `wire`, if it sent one.
    fn id_for(&mut self, kind: ChunkKind, wire: Option<&str>) -> MessageId {
        if let Some(wire) = wire {
            self.last = None;
            return self
                .by_wire_id
                .entry((kind, wire.to_owned()))
                .or_insert_with(|| MessageId::new(Uuid::now_v7().to_string()))
                .clone();
        }
        let id = match &self.last {
            Some(previous) if previous.kind == kind => previous.id.clone(),
            _ => MessageId::new(Uuid::now_v7().to_string()),
        };
        self.last = Some(Previous { kind, id: id.clone() });
        id
    }

    /// Maps a replayed user message. Hermes sends each user message as one chunk.
    fn user_chunk(&mut self, chunk: ContentChunk) -> Vec<SessionEventKind> {
        let ContentBlock::Text(text) = chunk.content else {
            tracing::debug!("ignoring non-text user content chunk");
            return Vec::new();
        };
        self.last = None;
        let mut events = vec![SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
            id: MessageId::new(Uuid::now_v7().to_string()),
            text: text.text,
            attachments: Vec::new(),
        })];
        let refused = hermes_flag(chunk.meta.as_ref(), "contentRefused") == Some(true);
        let first = chunk.message_id.is_none_or(|id| self.noticed.insert(id.0.to_string()));
        if refused && first {
            events.push(notice(NoticeLevel::Warning, REFUSED_NOTICE));
        }
        events
    }
}

/// Text of the notice that marks a summary Hermes wrote when it compacted the conversation.
const COMPACTION_NOTICE: &str = "Earlier conversation summarized";
/// Text of the notice after a message the model provider refused.
const REFUSED_NOTICE: &str = "The agent refused this content";

fn notice(level: NoticeLevel, text: &str) -> SessionEventKind {
    SessionEventKind::ItemAdded(TranscriptItem::Notice { level, text: text.to_owned() })
}

/// The boolean `_meta.hermes.<key>`; `None` when the key, `hermes` or `_meta` is missing or not a boolean. Other
/// keys under `_meta` are ignored.
fn hermes_flag(meta: Option<&Meta>, key: &str) -> Option<bool> {
    meta?.get("hermes")?.get(key)?.as_bool()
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
