//! Re-attach and snapshot catch-up: emits what a live stream missed, from the daemon's snapshot.

use dirigent_types::{
    MessageId, NoticeLevel, SessionEventKind, SessionState, StopReason, ToolCall, ToolCallId, ToolCallStatus,
    ToolContent, ToolKind, TranscriptItem,
};
use serde_json::Value;

use super::events::notice;
use super::extras::{compaction_from_message, custom_message, goal_info, reasoning_controls, subagent_info};
use super::tools::{result_text, title_for, tool_kind, tool_update};
use super::{MapState, blocks_of, fold_timestamp, message_id, text_of, user_id};
use crate::wire::message::decode_message;
use crate::wire::{BlockWire, MessageWire, ReplayInfo, Role, SnapshotWire};

/// Maps an attach response. The snapshot's state (goal, reasoning level, sub-agents) is always reported.
///
/// With a complete replay nothing was missed, so no transcript items are emitted. Otherwise the snapshot
/// messages are folded: when the window overlaps what was already shown, only messages newer than the last folded
/// timestamp become items; when it does not, the whole transcript is replaced. A message that fails to decode
/// becomes a warning notice at its position.
pub fn map_attach(
    state: &mut MapState,
    snapshot: &SnapshotWire,
    replay: &ReplayInfo,
) -> Vec<SessionEventKind> {
    if !snapshot.last_event_cursor.generation.is_empty() {
        state.note_cursor(&snapshot.last_event_cursor);
    }
    state.thinking_levels.clone_from(&snapshot.state.available_thinking_levels);
    let mut out = Vec::new();
    if replay.status != "complete" {
        catch_up(state, snapshot, &mut out);
    }
    running_state(state, snapshot.is_streaming(), &mut out);
    if let Some(goal) = &snapshot.state.goal {
        out.push(SessionEventKind::GoalUpdated(goal_info(goal)));
    }
    if let Some(level) = snapshot.state.thinking_level.as_deref().filter(|l| !l.is_empty()) {
        out.push(reasoning_controls(level, &state.thinking_levels));
    }
    out.push(SessionEventKind::SubagentsUpdated {
        changed: snapshot.children.iter().filter_map(subagent_info).collect(),
        removed: Vec::new(),
        resync: true,
    });
    out
}

/// `Running` when the agent streams; `Idle` (after a `TurnEnded`) when it stopped while we were away.
fn running_state(state: &mut MapState, streaming: bool, out: &mut Vec<SessionEventKind>) {
    if streaming && !state.running {
        state.running = true;
        out.push(SessionEventKind::StateChanged(SessionState::Running));
    } else if !streaming && state.running {
        state.running = false;
        state.open = None;
        out.push(SessionEventKind::TurnEnded { stop_reason: StopReason::Other("reattached".to_owned()) });
        out.push(SessionEventKind::StateChanged(SessionState::Idle));
    }
}

/// Emits the transcript part of a catch-up: new messages on overlap, a replacement otherwise.
fn catch_up(state: &mut MapState, snapshot: &SnapshotWire, out: &mut Vec<SessionEventKind>) {
    let decoded: Vec<Result<MessageWire, String>> =
        snapshot.messages.iter().map(|v| decode_message(v).map_err(|e| e.to_string())).collect();
    let oldest = decoded.iter().filter_map(|m| m.as_ref().ok()).filter_map(|m| m.timestamp).min();
    let overlap = oldest.is_some_and(|t| t <= state.last_folded_ms);
    if !overlap {
        state.user_ordinal = 0;
        state.assistant_ordinal = 0;
        state.compaction_ordinal = 0;
        state.last_folded_ms = 0;
        state.open = None;
        state.tools.clear();
    }
    let mut events = Vec::new();
    if !overlap && snapshot.history_before_entry_id.is_some() {
        events.push(notice(NoticeLevel::Info, "Earlier Prime messages are not shown".to_owned()));
    }
    let cutoff = state.last_folded_ms;
    for message in &decoded {
        match message {
            Ok(msg) if !overlap || msg.timestamp.is_some_and(|t| t > cutoff) => {
                fold_message(state, msg, &mut events);
            }
            Ok(_) => {}
            Err(reason) => {
                events.push(notice(
                    NoticeLevel::Warning,
                    format!("A Prime message could not be read: {reason}"),
                ));
            }
        }
    }
    if overlap {
        out.extend(events);
    } else {
        let (items, rest) = collapse(events);
        out.push(SessionEventKind::TranscriptReplaced { items });
        out.extend(rest);
    }
}

/// Folds `ItemAdded` and `ToolCallUpdated` events into a list of items. Other events are returned as they were.
fn collapse(events: Vec<SessionEventKind>) -> (Vec<TranscriptItem>, Vec<SessionEventKind>) {
    let mut items: Vec<TranscriptItem> = Vec::new();
    let mut rest = Vec::new();
    for event in events {
        match event {
            SessionEventKind::ItemAdded(item) => items.push(item),
            SessionEventKind::ToolCallUpdated(update) => {
                let call = items.iter_mut().find_map(|i| match i {
                    TranscriptItem::ToolCall(c) if c.id == update.id => Some(c),
                    _ => None,
                });
                if let Some(call) = call {
                    if let Some(status) = update.status {
                        call.status = status;
                    }
                    if let Some(content) = update.content {
                        call.content = content;
                    }
                }
            }
            other => rest.push(other),
        }
    }
    (items, rest)
}

/// Turns one decoded snapshot message into events, advancing the ordinals and the fold timestamp.
fn fold_message(state: &mut MapState, msg: &MessageWire, out: &mut Vec<SessionEventKind>) {
    fold_timestamp(state, msg.timestamp);
    match msg.role {
        Role::User => {
            state.user_ordinal += 1;
            out.push(SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
                id: MessageId::new(user_id(&state.agent_session_id, state.user_ordinal)),
                text: text_of(msg),
                attachments: Vec::new(),
            }));
        }
        Role::Assistant => {
            state.assistant_ordinal += 1;
            let items = assistant_items(&state.agent_session_id, state.assistant_ordinal, msg);
            out.extend(items.into_iter().map(SessionEventKind::ItemAdded));
            if let Some(error) = &msg.error_message {
                out.push(notice(NoticeLevel::Error, error.clone()));
            }
        }
        Role::ToolResult => {
            if let Some(id) = &msg.tool_call_id {
                let status = if msg.is_error { ToolCallStatus::Failed } else { ToolCallStatus::Completed };
                let text = result_text(&Value::String(text_of(msg)));
                out.push(tool_update(id, Some(status), text));
            }
        }
        Role::BashExecution => out.push(SessionEventKind::ItemAdded(bash_item(msg))),
        Role::CompactionSummary => compaction_from_message(state, msg, out),
        Role::Custom | Role::BranchSummary => custom_message(msg, out),
        Role::Other(_) => {}
    }
}

/// A finished user bash run. Its run id is not in the snapshot, so the id is derived from the timestamp.
fn bash_item(msg: &MessageWire) -> TranscriptItem {
    let command = msg.command.clone().unwrap_or_default();
    let failed = msg.cancelled || msg.exit_code.is_some_and(|c| c != 0);
    let output = msg.output.clone().unwrap_or_default();
    TranscriptItem::ToolCall(ToolCall {
        id: ToolCallId::new(format!("bash:t{}", msg.timestamp.unwrap_or_default())),
        title: command.chars().take(120).collect(),
        kind: ToolKind::Execute,
        status: if failed { ToolCallStatus::Failed } else { ToolCallStatus::Completed },
        content: if output.is_empty() { Vec::new() } else { vec![ToolContent::Text { text: output }] },
        locations: Vec::new(),
        raw_input: Some(serde_json::json!({ "command": command })),
    })
}

/// Items of an assistant message, ids as the live stream would have made them.
fn assistant_items(sid: &str, n: u64, msg: &MessageWire) -> Vec<TranscriptItem> {
    let mut items = Vec::new();
    for (k, block) in blocks_of(msg) {
        let id = message_id(sid, n, k);
        match block {
            BlockWire::Text(text) if !text.is_empty() => {
                items.push(TranscriptItem::AgentMessage { id, text });
            }
            BlockWire::Thinking(text) if !text.is_empty() => items.push(TranscriptItem::Thought { id, text }),
            BlockWire::ToolCall { id: call_id, name, arguments } => {
                items.push(TranscriptItem::ToolCall(ToolCall {
                    id: ToolCallId::new(call_id),
                    title: title_for(&name, &arguments),
                    kind: tool_kind(&name),
                    status: ToolCallStatus::Pending,
                    content: Vec::new(),
                    locations: Vec::new(),
                    raw_input: (!arguments.is_null()).then_some(arguments),
                }));
            }
            _ => {}
        }
    }
    items
}
