//! Live event mapping: one decoded `session_event` in, Dirigent session events out.

use dirigent_types::{MessageId, NoticeLevel, SessionEventKind, SessionState, StopReason, TranscriptItem};

use super::extras::{self, compaction_end, compaction_start, custom_message, goal_info};
use super::tools::{self, result_text, tool_update};
use super::{
    Diff, MapState, ToolEntry, blocks_of, diff_text, fold_timestamp, log_drift, message_id, open_message,
    text_of, user_id,
};
use crate::wire::{BlockWire, EventWire, MessageWire, Role};

/// Maps one live session event to Dirigent session events.
pub fn map_event(state: &mut MapState, event: &EventWire) -> Vec<SessionEventKind> {
    let mut out = Vec::new();
    match event {
        EventWire::AgentStart => {
            if !state.running {
                state.running = true;
                out.push(SessionEventKind::StateChanged(SessionState::Running));
            }
        }
        EventWire::AgentEnd { aborted } => agent_end(state, *aborted, &mut out),
        EventWire::MessageStart(msg) => message_start(state, msg, &mut out),
        EventWire::MessageUpdate { message, .. } => {
            if message.role == Role::Assistant {
                open_message(state);
                fold_blocks(state, message, &mut out);
            }
        }
        EventWire::MessageEnd(msg) => message_end(state, msg, &mut out),
        EventWire::ToolExecutionStart { tool_call_id, tool_name, args } => {
            tools::tool_start(state, tool_call_id, tool_name, args, &mut out);
        }
        EventWire::ToolExecutionUpdate { tool_call_id, partial_result } => {
            out.push(tool_update(tool_call_id, None, result_text(partial_result)));
        }
        EventWire::ToolExecutionEnd { tool_call_id, is_error, result } => {
            tools::tool_end(state, tool_call_id, *is_error, result, &mut out);
        }
        EventWire::BashStart { run_id, command } => {
            tools::bash_start(state, run_id, command.as_deref(), &mut out);
        }
        EventWire::BashOutput { chunk } => tools::bash_output(state, chunk, &mut out),
        EventWire::BashEnd { exit_code, cancelled, .. } => {
            tools::bash_end(state, *exit_code, *cancelled, &mut out);
        }
        EventWire::AutoRetryStart { attempt, max_attempts, delay_ms } => {
            let text = format!("retry {attempt}/{max_attempts} in {delay_ms} ms");
            out.push(notice(NoticeLevel::Warning, text));
        }
        EventWire::AutoRetryEnd { success: false, final_error } => {
            let text = final_error.clone().unwrap_or_else(|| "retry failed".to_owned());
            out.push(notice(NoticeLevel::Error, text));
        }
        EventWire::CompactionStart { reason } => compaction_start(state, reason, &mut out),
        EventWire::CompactionSummaryDelta { delta } => {
            state.compaction_summary.push_str(delta);
            tools::cap_tail(&mut state.compaction_summary);
        }
        EventWire::CompactionEnd(end) => compaction_end(state, end, &mut out),
        EventWire::GoalUpdate(goal) => out.push(SessionEventKind::GoalUpdated(goal_info(goal))),
        EventWire::RlmChildUpdate(child) => extras::subagent_update(child, &mut out),
        EventWire::RefineComplete(result) => out.push(extras::refine_complete(result)),
        EventWire::RefineFailed { error } => out.push(extras::refine_failed(error)),
        EventWire::ThinkingLevelChanged { level } => {
            out.push(extras::reasoning_controls(level, &state.thinking_levels));
        }
        EventWire::TurnStart
        | EventWire::TurnEnd
        | EventWire::AutoRetryEnd { success: true, .. }
        | EventWire::SessionActionUpdate(_)
        | EventWire::Other { .. } => {}
    }
    out
}

/// Ends the turn: drains the open message, then emits `TurnEnded` and `Idle`.
fn agent_end(state: &mut MapState, aborted: bool, out: &mut Vec<SessionEventKind>) {
    let stop = stop_reason(state.stop.as_deref(), aborted);
    state.open = None;
    state.stop = None;
    state.running = false;
    out.push(SessionEventKind::TurnEnded { stop_reason: stop });
    out.push(SessionEventKind::StateChanged(SessionState::Idle));
}

/// Maps a Prime stop reason to Dirigent's. `aborted` wins over the message's own reason.
pub(crate) fn stop_reason(stop: Option<&str>, aborted: bool) -> StopReason {
    if aborted {
        return StopReason::Cancelled;
    }
    match stop {
        None | Some("stop" | "toolUse") => StopReason::EndTurn,
        Some("length") => StopReason::MaxTokens,
        Some("aborted") => StopReason::Cancelled,
        Some(other) => StopReason::Other(other.to_owned()),
    }
}

/// A message starts. A user message is emitted unless it echoes the head of our own-prompt FIFO. Custom and
/// branch-summary rows become agent notes here (their `message_end` repeats them and is ignored).
fn message_start(state: &mut MapState, msg: &MessageWire, out: &mut Vec<SessionEventKind>) {
    match msg.role {
        Role::User => {
            let text = text_of(msg);
            if state.own_prompts.front().is_some_and(|head| *head == text) {
                state.own_prompts.pop_front();
                return;
            }
            state.user_ordinal += 1;
            let id = user_id(&state.agent_session_id, state.user_ordinal);
            out.push(SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
                id: MessageId::new(id),
                text,
                attachments: Vec::new(),
            }));
        }
        Role::Assistant => {
            open_message(state);
        }
        Role::Custom | Role::BranchSummary => custom_message(msg, out),
        _ => {}
    }
}

/// A message ends. Assistant messages flush their remaining text, record the stop reason and any error. Every
/// role folds its timestamp, so a later catch-up does not repeat it.
fn message_end(state: &mut MapState, msg: &MessageWire, out: &mut Vec<SessionEventKind>) {
    fold_timestamp(state, msg.timestamp);
    if msg.role != Role::Assistant {
        return;
    }
    open_message(state);
    fold_blocks(state, msg, out);
    state.stop.clone_from(&msg.stop_reason);
    if let Some(error) = &msg.error_message {
        out.push(notice(NoticeLevel::Error, error.clone()));
    }
    state.open = None;
}

/// Emits the text and thinking that the full message reports beyond what was already shown, and records the
/// tool calls it announces.
fn fold_blocks(state: &mut MapState, msg: &MessageWire, out: &mut Vec<SessionEventKind>) {
    let ordinal = open_message(state);
    for (k, block) in blocks_of(msg) {
        match block {
            BlockWire::Text(text) => chunk_block(state, ordinal, k, &text, false, out),
            BlockWire::Thinking(text) => chunk_block(state, ordinal, k, &text, true, out),
            BlockWire::ToolCall { id, name, arguments } => {
                state.tools.insert(id, ToolEntry { name, args: arguments });
            }
            BlockWire::Other(_) => {}
        }
    }
}

/// Appends the part of block `k` that is new relative to what was emitted for it.
fn chunk_block(
    state: &mut MapState,
    ordinal: u64,
    k: usize,
    full: &str,
    thought: bool,
    out: &mut Vec<SessionEventKind>,
) {
    let sid = state.agent_session_id.clone();
    let open = state.open.get_or_insert_with(|| super::OpenMessage { ordinal, emitted: Vec::new() });
    if open.emitted.len() <= k {
        open.emitted.resize(k + 1, String::new());
    }
    let shown = open.emitted[k].clone();
    match diff_text(&shown, full) {
        Diff::Same => {}
        Diff::Append(text) => {
            open.emitted[k].push_str(&text);
            let id = message_id(&sid, ordinal, k);
            out.push(if thought {
                SessionEventKind::ThoughtChunk { id, text }
            } else {
                SessionEventKind::AgentMessageChunk { id, text }
            });
        }
        Diff::Drift => log_drift(state),
    }
}

/// A notice from the agent.
pub(crate) fn notice(level: NoticeLevel, text: String) -> SessionEventKind {
    SessionEventKind::ItemAdded(TranscriptItem::Notice { level, text })
}
