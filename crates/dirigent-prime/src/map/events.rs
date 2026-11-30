//! Live event mapping: one decoded `session_event` in, Dirigent session events out.

use dirigent_types::{
    Compaction, CompactionReason, CompactionStatus, GoalInfo, GoalStatus, NoticeLevel, RefinementInfo,
    RefinementStatus, SessionEventKind, StopReason, SubagentInfo, SubagentStatus, ToolCall, ToolCallId,
    ToolCallStatus, ToolCallUpdate, ToolContent, ToolKind, TranscriptItem,
};
use serde_json::Value;

use super::{
    Diff, MapState, ToolEntry, blocks_of, compaction_id, diff_text, fold_timestamp, log_drift, message_id,
    open_message, text_of, user_id,
};
use crate::wire::payload::{ChildRowWire, CompactionEndWire, GoalWire, RefinementResultWire};
use crate::wire::{BlockWire, EventWire, MessageWire, Role};

/// Maps one live session event to Dirigent session events.
pub fn map_event(state: &mut MapState, event: &EventWire) -> Vec<SessionEventKind> {
    let mut out = Vec::new();
    match event {
        EventWire::AgentStart => {
            if !state.running {
                state.running = true;
                out.push(SessionEventKind::StateChanged(dirigent_types::SessionState::Running));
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
        EventWire::ToolExecutionStart { tool_call_id, tool_name } => {
            tool_start(state, tool_call_id, tool_name, &mut out);
        }
        EventWire::ToolExecutionEnd { tool_call_id, is_error } => {
            let status = if *is_error { ToolCallStatus::Failed } else { ToolCallStatus::Completed };
            out.push(tool_status(tool_call_id, status));
        }
        EventWire::BashStart { run_id } => bash_start(state, run_id, &mut out),
        EventWire::BashOutput { chunk } => bash_output(state, chunk, &mut out),
        EventWire::BashEnd { exit_code, cancelled, .. } => bash_end(state, *exit_code, *cancelled, &mut out),
        EventWire::AutoRetryStart { attempt, max_attempts, delay_ms } => {
            let text = format!("retry {attempt}/{max_attempts} in {delay_ms} ms");
            out.push(notice(NoticeLevel::Warning, text));
        }
        EventWire::AutoRetryEnd { success: false, final_error } => {
            let text = final_error.clone().unwrap_or_else(|| "retry failed".to_owned());
            out.push(notice(NoticeLevel::Error, text));
        }
        EventWire::CompactionStart { reason } => compaction_start(state, reason, &mut out),
        EventWire::CompactionEnd(end) => compaction_end(state, end, &mut out),
        EventWire::GoalUpdate(goal) => out.push(SessionEventKind::GoalUpdated(goal_info(goal))),
        EventWire::RlmChildUpdate(child) => subagent_update(child, &mut out),
        EventWire::RefineComplete(result) => out.push(refine_complete(result)),
        EventWire::RefineFailed { error } => out.push(SessionEventKind::RefinementUpdated(RefinementInfo {
            status: RefinementStatus::Failed,
            summary: None,
            applied_edits: Vec::new(),
            error: Some(error.clone()),
        })),
        // `thinking_level_changed` needs a `ModelChanged` event the contract does not define yet; dropped.
        EventWire::ThinkingLevelChanged { .. }
        | EventWire::TurnStart
        | EventWire::TurnEnd
        | EventWire::ToolExecutionUpdate { .. }
        | EventWire::AutoRetryEnd { success: true, .. }
        | EventWire::SessionActionUpdate(_)
        | EventWire::CompactionSummaryDelta { .. }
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
    out.push(SessionEventKind::StateChanged(dirigent_types::SessionState::Idle));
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
        Some("error") => StopReason::Other("error".to_owned()),
        Some(other) => StopReason::Other(other.to_owned()),
    }
}

/// A message starts. A user message is emitted unless it echoes the head of our own-prompt FIFO.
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
                id: dirigent_types::MessageId::new(id),
                text,
                attachments: Vec::new(),
            }));
        }
        Role::Assistant => {
            open_message(state);
        }
        _ => {}
    }
}

/// A message ends. Assistant messages flush their remaining text, record the stop reason and any error.
fn message_end(state: &mut MapState, msg: &MessageWire, out: &mut Vec<SessionEventKind>) {
    if msg.role != Role::Assistant {
        return;
    }
    fold_timestamp(state, msg.timestamp);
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

/// Announces a tool call with its arguments taken from the assistant message that requested it.
fn tool_start(state: &mut MapState, tool_call_id: &str, tool_name: &str, out: &mut Vec<SessionEventKind>) {
    let entry = state
        .tools
        .entry(tool_call_id.to_owned())
        .or_insert_with(|| ToolEntry { name: tool_name.to_owned(), args: Value::Null });
    let title = title_for(tool_name, &entry.args);
    let kind = tool_kind(&entry.name);
    out.push(SessionEventKind::ItemAdded(TranscriptItem::ToolCall(ToolCall {
        id: ToolCallId::new(tool_call_id),
        title,
        kind,
        status: ToolCallStatus::InProgress,
        content: Vec::new(),
        locations: Vec::new(),
        raw_input: Some(entry.args.clone()),
    })));
}

/// Kind of a tool, as the ACP adapter names them.
pub(crate) fn tool_kind(name: &str) -> ToolKind {
    match name {
        "python_repl" | "python" | "ipython" | "bash" => ToolKind::Execute,
        "read" => ToolKind::Read,
        "edit" | "write" => ToolKind::Edit,
        _ => ToolKind::Other,
    }
}

/// Title of a tool call: `args.command`, else `args.path`, else the tool name. At most 120 characters.
pub(crate) fn title_for(name: &str, args: &Value) -> String {
    let raw = args
        .get("command")
        .and_then(Value::as_str)
        .or_else(|| args.get("path").and_then(Value::as_str))
        .unwrap_or(name);
    raw.chars().take(120).collect()
}

/// A status-only update of a tool call.
pub(crate) fn tool_status(tool_call_id: &str, status: ToolCallStatus) -> SessionEventKind {
    SessionEventKind::ToolCallUpdated(ToolCallUpdate {
        id: ToolCallId::new(tool_call_id),
        title: None,
        kind: None,
        status: Some(status),
        content: None,
        locations: None,
        raw_input: None,
    })
}

/// A notice from the agent.
pub(crate) fn notice(level: NoticeLevel, text: String) -> SessionEventKind {
    SessionEventKind::ItemAdded(TranscriptItem::Notice { level, text })
}

/// A custom or branch-summary message. Shown as an agent note when the daemon marks it for display; hidden otherwise.
pub(crate) fn custom_message(msg: &MessageWire, out: &mut Vec<SessionEventKind>) {
    if !msg.display {
        return;
    }
    let kind = msg.custom_type.clone().unwrap_or_else(|| "custom".to_owned());
    out.push(SessionEventKind::ItemAdded(TranscriptItem::AgentNote { kind, text: text_of(msg) }));
}

fn bash_start(state: &mut MapState, run_id: &str, out: &mut Vec<SessionEventKind>) {
    state.bash = Some(run_id.to_owned());
    state.bash_tail.clear();
    out.push(SessionEventKind::ItemAdded(TranscriptItem::ToolCall(ToolCall {
        id: ToolCallId::new(format!("bash:{run_id}")),
        title: "bash".to_owned(),
        kind: ToolKind::Execute,
        status: ToolCallStatus::InProgress,
        content: Vec::new(),
        locations: Vec::new(),
        raw_input: None,
    })));
}

fn bash_output(state: &mut MapState, chunk: &str, out: &mut Vec<SessionEventKind>) {
    let Some(run_id) = state.bash.clone() else {
        return;
    };
    state.bash_tail.push_str(chunk);
    if state.bash_tail.len() > super::OUTPUT_CAP {
        let mut cut = state.bash_tail.len() - super::OUTPUT_CAP;
        while !state.bash_tail.is_char_boundary(cut) {
            cut += 1;
        }
        state.bash_tail.drain(..cut);
    }
    out.push(SessionEventKind::ToolCallUpdated(ToolCallUpdate {
        id: ToolCallId::new(format!("bash:{run_id}")),
        title: None,
        kind: None,
        status: None,
        content: Some(vec![ToolContent::Text { text: state.bash_tail.clone() }]),
        locations: None,
        raw_input: None,
    }));
}

fn bash_end(state: &mut MapState, exit_code: Option<i64>, cancelled: bool, out: &mut Vec<SessionEventKind>) {
    let Some(run_id) = state.bash.take() else {
        return;
    };
    let failed = cancelled || exit_code.is_some_and(|c| c != 0);
    let status = if failed { ToolCallStatus::Failed } else { ToolCallStatus::Completed };
    out.push(tool_status(&format!("bash:{run_id}"), status));
}

fn compaction_start(state: &mut MapState, reason: &str, out: &mut Vec<SessionEventKind>) {
    state.compaction_ordinal += 1;
    let id = compaction_id(&state.agent_session_id, state.compaction_ordinal);
    state.compaction = Some(id.clone());
    let mut item = Compaction::new(id, CompactionStatus::InProgress);
    item.reason = Some(compaction_reason(reason));
    out.push(SessionEventKind::ItemAdded(TranscriptItem::Compaction(item)));
}

fn compaction_end(state: &mut MapState, end: &CompactionEndWire, out: &mut Vec<SessionEventKind>) {
    let id = state.compaction.take().unwrap_or_else(|| {
        state.compaction_ordinal += 1;
        compaction_id(&state.agent_session_id, state.compaction_ordinal)
    });
    let status = if end.aborted {
        CompactionStatus::Cancelled
    } else if end.error_message.is_some() {
        CompactionStatus::Failed
    } else {
        CompactionStatus::Completed
    };
    let mut item = Compaction::new(id, status);
    item.reason = Some(compaction_reason(&end.reason));
    item.summary.clone_from(&end.summary);
    item.tokens_before = (end.tokens_before > 0).then_some(end.tokens_before);
    item.error.clone_from(&end.error_message);
    item.will_retry = end.will_retry;
    out.push(SessionEventKind::ItemAdded(TranscriptItem::Compaction(item)));
}

fn compaction_reason(reason: &str) -> CompactionReason {
    match reason {
        "manual" => CompactionReason::Manual,
        "threshold" => CompactionReason::Threshold,
        "overflow" => CompactionReason::Overflow,
        other => CompactionReason::Other(other.to_owned()),
    }
}

/// The goal as Dirigent shows it. `None` when the goal is idle with no objective, which means cleared.
fn goal_info(goal: &GoalWire) -> Option<GoalInfo> {
    if goal.status == "idle" && goal.objective.is_none() {
        return None;
    }
    Some(GoalInfo {
        id: goal.goal_id.clone(),
        objective: goal.objective.clone().unwrap_or_default(),
        status: goal_status(&goal.status),
        token_budget: goal.token_budget,
        tokens_used: goal.tokens_used,
        // The wire goal does not carry elapsed time; the UI shows 0 until the daemon sends it.
        time_used_seconds: 0,
        continuations_used: goal.continuations_used,
        last_reason: goal.last_reason.clone(),
        last_error: goal.last_error.clone(),
    })
}

fn goal_status(status: &str) -> GoalStatus {
    match status {
        "idle" => GoalStatus::Idle,
        "active" => GoalStatus::Active,
        "paused" => GoalStatus::Paused,
        "budget_limited" => GoalStatus::BudgetLimited,
        "complete" => GoalStatus::Complete,
        "error" => GoalStatus::Error,
        _ => GoalStatus::Other,
    }
}

/// A sub-agent row changed. Rows that do not decode are dropped.
fn subagent_update(child: &Value, out: &mut Vec<SessionEventKind>) {
    let Ok(row) = serde_json::from_value::<ChildRowWire>(child.clone()) else {
        return;
    };
    let info = SubagentInfo {
        id: row.id.clone(),
        parent_id: row.parent_id.clone(),
        name: row.label.clone().unwrap_or_else(|| row.id.clone()),
        label: row.label.clone(),
        goal: None,
        status: subagent_status(&row.status),
        model: None,
        duration_ms: Some(row.duration_ms),
        tool_count: None,
        last_tool: None,
        answer_preview: row.answer_preview.clone(),
        error: row.error.clone(),
        accepting_steer: false,
        handle: Some(row.active_session_id.clone()),
    };
    out.push(SessionEventKind::SubagentsUpdated { changed: vec![info], removed: Vec::new(), resync: false });
}

fn subagent_status(status: &str) -> SubagentStatus {
    match status {
        "running" => SubagentStatus::Running,
        "done" => SubagentStatus::Done,
        "error" => SubagentStatus::Error,
        "cancelled" => SubagentStatus::Cancelled,
        _ => SubagentStatus::Other,
    }
}

fn refine_complete(result: &RefinementResultWire) -> SessionEventKind {
    SessionEventKind::RefinementUpdated(RefinementInfo {
        status: RefinementStatus::Complete,
        summary: Some(result.summary.clone()),
        applied_edits: Vec::new(),
        error: None,
    })
}
