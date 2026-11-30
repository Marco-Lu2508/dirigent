//! Re-attach and snapshot catch-up: emits what a live stream missed, from the daemon's snapshot.

use dirigent_types::{
    MessageId, NoticeLevel, SessionEventKind, SessionState, ToolCall, ToolCallId, ToolCallStatus, TranscriptItem,
};
use serde::Deserialize;
use serde_json::Value;

use super::events::{notice, tool_kind, title_for};
use super::{MapState, user_id};
use crate::wire::payload::ReplayInfo;
use crate::wire::message::decode_message;
use crate::wire::{BlockWire, MessageWire, Role};

/// The snapshot of a session as the attach response carries it. Messages stay raw: each is decoded alone.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SnapshotWire {
    /// Messages of the window, oldest first.
    pub messages: Vec<Value>,
    /// Whether the agent is streaming right now.
    pub is_streaming: bool,
}

/// Maps a re-attach. With a complete replay nothing is emitted. Otherwise the snapshot is folded: messages newer
/// than the last folded timestamp are emitted when they overlap it, and the rest is replaced.
pub fn map_attach(state: &mut MapState, snapshot: &SnapshotWire, replay: &ReplayInfo) -> Vec<SessionEventKind> {
    let mut out = Vec::new();
    if replay.status == "complete" && !snapshot.is_streaming {
        return out;
    }
    if replay.status == "complete" {
        state.running = true;
        out.push(SessionEventKind::StateChanged(SessionState::Running));
        return out;
    }
    let decoded: Vec<Result<MessageWire, String>> = snapshot
        .messages
        .iter()
        .map(|v| decode_message(v).map_err(|e| e.to_string()))
        .collect();
    let overlap = decoded
        .iter()
        .filter_map(|m| m.as_ref().ok())
        .filter_map(|m| m.timestamp)
        .min()
        .is_some_and(|oldest| oldest <= state.last_folded_ms);
    let bad = decoded.iter().filter(|m| m.is_err()).count();
    if bad > 0 {
        out.push(notice(NoticeLevel::Warning, format!("{bad} Prime messages could not be read")));
    }
    if overlap {
        for msg in decoded.iter().filter_map(|m| m.as_ref().ok()) {
            if msg.timestamp.is_some_and(|t| t > state.last_folded_ms) {
                fold_message(state, msg, &mut out);
            }
        }
    } else {
        let items = snapshot_items(state, &decoded);
        out.push(SessionEventKind::TranscriptReplaced { items });
    }
    if snapshot.is_streaming {
        state.running = true;
        out.push(SessionEventKind::StateChanged(SessionState::Running));
    }
    out
}

/// Turns one decoded snapshot message into complete items, advancing the ordinals and the fold timestamp.
fn fold_message(state: &mut MapState, msg: &MessageWire, out: &mut Vec<SessionEventKind>) {
    if let Some(t) = msg.timestamp {
        state.last_folded_ms = state.last_folded_ms.max(t);
    }
    match msg.role {
        Role::User => {
            state.user_ordinal += 1;
            out.push(SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
                id: MessageId::new(user_id(&state.agent_session_id, state.user_ordinal)),
                text: super::text_of(msg),
                attachments: Vec::new(),
            }));
        }
        Role::Assistant => {
            state.assistant_ordinal += 1;
            let n = state.assistant_ordinal;
            for item in assistant_items(&state.agent_session_id, n, msg) {
                out.push(SessionEventKind::ItemAdded(item));
            }
        }
        Role::Custom | Role::BranchSummary => super::events::custom_message(msg, out),
        _ => {}
    }
}

/// Items of an assistant message, ids as the live stream would have made them.
fn assistant_items(sid: &str, n: u64, msg: &MessageWire) -> Vec<TranscriptItem> {
    let mut items = Vec::new();
    for (k, block) in super::blocks_of(msg) {
        let id = super::message_id(sid, n, k).0;
        match block {
            BlockWire::Text(text) => items.push(TranscriptItem::AgentMessage { id: MessageId::new(id), text }),
            BlockWire::Thinking(text) => items.push(TranscriptItem::Thought { id: MessageId::new(id), text }),
            BlockWire::ToolCall { id: call_id, name, arguments } => {
                items.push(TranscriptItem::ToolCall(ToolCall {
                    id: ToolCallId::new(call_id),
                    title: title_for(&name, &arguments),
                    kind: tool_kind(&name),
                    status: ToolCallStatus::Pending,
                    content: Vec::new(),
                    locations: Vec::new(),
                    raw_input: Some(arguments),
                }));
            }
            BlockWire::Other(_) => {}
        }
    }
    items
}

/// The whole conversation as items, for a `TranscriptReplaced` where the stream cannot be joined.
fn snapshot_items(state: &mut MapState, decoded: &[Result<MessageWire, String>]) -> Vec<TranscriptItem> {
    let mut items = Vec::new();
    for msg in decoded.iter().filter_map(|m| m.as_ref().ok()) {
        if let Some(t) = msg.timestamp {
            state.last_folded_ms = state.last_folded_ms.max(t);
        }
        match msg.role {
            Role::User => {
                state.user_ordinal += 1;
                items.push(TranscriptItem::UserMessage {
                    id: MessageId::new(user_id(&state.agent_session_id, state.user_ordinal)),
                    text: super::text_of(msg),
                    attachments: Vec::new(),
                });
            }
            Role::Assistant => {
                state.assistant_ordinal += 1;
                items.extend(assistant_items(&state.agent_session_id, state.assistant_ordinal, msg));
            }
            _ => {}
        }
    }
    items
}
