//! Compaction, goal, autonomy, sub-agents, refinement, reasoning control and agent-originated notes.

use dirigent_types::{
    AutonomyInfo, AutonomyLimits, Compaction, CompactionReason, CompactionStatus, ControlChoice, ControlKind,
    ControlOption, ControlSource, ControlValue, GoalInfo, GoalStatus, RefinementInfo, RefinementStatus,
    SessionControls, SessionEventKind, SubagentInfo, SubagentStatus, TranscriptItem,
};
use serde_json::Value;

use super::{MapState, compaction_id, text_of};
use crate::wire::payload::{
    AutonomyStatusWire, ChildRowWire, CompactionEndWire, GoalWire, RefinementResultWire, limit,
};
use crate::wire::{MessageWire, Role};

/// Control id of the reasoning picker. Drivers answer `SetControl` for it with `set_thinking_level`.
pub const REASONING_CONTROL_ID: &str = "reasoning";

fn item(c: Compaction) -> SessionEventKind {
    SessionEventKind::ItemAdded(TranscriptItem::Compaction(c))
}

/// `compaction_start`: an in-progress compaction item.
pub(crate) fn compaction_start(state: &mut MapState, reason: &str, out: &mut Vec<SessionEventKind>) {
    state.compaction_ordinal += 1;
    state.compaction_summary.clear();
    let id = compaction_id(&state.agent_session_id, state.compaction_ordinal);
    state.compaction = Some(id.clone());
    let mut c = Compaction::new(id, CompactionStatus::InProgress);
    c.reason = Some(compaction_reason(reason));
    out.push(item(c));
}

/// `compaction_end`: the same item, now completed, failed or cancelled. The summary is the one the event carries,
/// else the text of the `compaction_summary_delta` events seen since the start.
pub(crate) fn compaction_end(state: &mut MapState, end: &CompactionEndWire, out: &mut Vec<SessionEventKind>) {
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
    let streamed = std::mem::take(&mut state.compaction_summary);
    let streamed = (!streamed.is_empty() && status == CompactionStatus::Completed).then_some(streamed);
    let mut c = Compaction::new(id, status);
    c.reason = Some(compaction_reason(&end.reason));
    c.summary = end.summary.clone().or(streamed);
    c.tokens_before = (end.tokens_before > 0).then_some(end.tokens_before);
    c.error.clone_from(&end.error_message);
    c.will_retry = end.will_retry;
    out.push(item(c));
}

/// A compaction summary message from a snapshot: a completed compaction with its text.
pub(crate) fn compaction_from_message(
    state: &mut MapState,
    msg: &MessageWire,
    out: &mut Vec<SessionEventKind>,
) {
    state.compaction_ordinal += 1;
    let id = compaction_id(&state.agent_session_id, state.compaction_ordinal);
    let mut c = Compaction::new(id, CompactionStatus::Completed);
    let text = msg.summary.clone().unwrap_or_else(|| text_of(msg));
    c.summary = (!text.is_empty()).then_some(text);
    c.tokens_before = msg.tokens_before.filter(|n| *n > 0);
    out.push(item(c));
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
pub(crate) fn goal_info(goal: &GoalWire) -> Option<GoalInfo> {
    if goal.status == "idle" && goal.objective.is_none() {
        return None;
    }
    Some(GoalInfo {
        id: goal.goal_id.clone(),
        objective: goal.objective.clone().unwrap_or_default(),
        status: match goal.status.as_str() {
            "idle" => GoalStatus::Idle,
            "active" => GoalStatus::Active,
            "paused" => GoalStatus::Paused,
            "budget_limited" => GoalStatus::BudgetLimited,
            "complete" => GoalStatus::Complete,
            "error" => GoalStatus::Error,
            _ => GoalStatus::Other,
        },
        token_budget: goal.token_budget,
        tokens_used: goal.tokens_used,
        time_used_seconds: goal.time_used_seconds,
        continuations_used: goal.continuations_used,
        last_reason: goal.last_reason.clone(),
        last_error: goal.last_error.clone(),
    })
}

/// The autonomy status of a custom row. The unlimited sentinel (and an absent limit) becomes `None`.
pub(crate) fn autonomy_info(status: &AutonomyStatusWire) -> AutonomyInfo {
    let l = &status.limits;
    AutonomyInfo {
        enabled: status.enabled,
        limits: AutonomyLimits {
            max_continuations: l.max_continuations.and_then(limit),
            max_turns: l.max_turns.and_then(limit),
            max_tokens: l.max_tokens.and_then(limit),
            timeout_ms: l.timeout_ms.and_then(limit),
        },
        continuations_used: status.continuations_used,
        turns_used: status.turns_used,
        tokens_used: status.tokens_used,
        gates: status.gates.commands.clone(),
        last_gate_failure: status.last_gate_failure.clone(),
    }
}

/// A custom or branch-summary message. `autonomous_status` also updates the autonomy info. The note is shown
/// when the daemon marks the row for display.
pub(crate) fn custom_message(msg: &MessageWire, out: &mut Vec<SessionEventKind>) {
    let branch = msg.role == Role::BranchSummary;
    let kind = if branch {
        "branch_summary".to_owned()
    } else {
        msg.custom_type.clone().unwrap_or_else(|| "custom".to_owned())
    };
    if kind == "autonomous_status" {
        let parsed =
            msg.details.as_ref().and_then(|d| serde_json::from_value::<AutonomyStatusWire>(d.clone()).ok());
        if let Some(status) = parsed {
            out.push(SessionEventKind::AutonomyUpdated(autonomy_info(&status)));
        }
    }
    if msg.display {
        let text = if branch { msg.summary.clone().unwrap_or_else(|| text_of(msg)) } else { text_of(msg) };
        out.push(SessionEventKind::ItemAdded(TranscriptItem::AgentNote { kind, text }));
    }
}

/// A sub-agent row, or `None` when it does not decode.
pub(crate) fn subagent_info(child: &Value) -> Option<SubagentInfo> {
    let row = serde_json::from_value::<ChildRowWire>(child.clone()).ok()?;
    Some(SubagentInfo {
        id: row.id.clone(),
        parent_id: row.parent_id.clone(),
        name: row.label.clone().unwrap_or_else(|| row.id.clone()),
        label: row.label.clone(),
        goal: None,
        status: match row.status.as_str() {
            "running" => SubagentStatus::Running,
            "done" => SubagentStatus::Done,
            "error" => SubagentStatus::Error,
            "cancelled" => SubagentStatus::Cancelled,
            _ => SubagentStatus::Other,
        },
        model: None,
        duration_ms: Some(row.duration_ms),
        tool_count: None,
        last_tool: None,
        answer_preview: row.answer_preview.clone(),
        error: row.error.clone(),
        accepting_steer: false,
        handle: Some(row.active_session_id.clone()),
    })
}

/// `rlm_child_update`: one sub-agent upserted. Rows that do not decode are dropped.
pub(crate) fn subagent_update(child: &Value, out: &mut Vec<SessionEventKind>) {
    if let Some(info) = subagent_info(child) {
        out.push(SessionEventKind::SubagentsUpdated {
            changed: vec![info],
            removed: Vec::new(),
            resync: false,
        });
    }
}

fn refinement(status: RefinementStatus, summary: Option<String>, error: Option<String>) -> SessionEventKind {
    SessionEventKind::RefinementUpdated(RefinementInfo { status, summary, applied_edits: Vec::new(), error })
}

/// `refine_complete`.
pub(crate) fn refine_complete(result: &RefinementResultWire) -> SessionEventKind {
    refinement(RefinementStatus::Complete, Some(result.summary.clone()), None)
}

/// A `refine` command that Prime accepted.
#[must_use]
pub fn refine_started() -> SessionEventKind {
    refinement(RefinementStatus::Running, None, None)
}

/// `refine_failed`.
pub(crate) fn refine_failed(error: &str) -> SessionEventKind {
    refinement(RefinementStatus::Failed, None, Some(error.to_owned()))
}

/// A succeeded `delete_rlm_subagent`.
#[must_use]
pub fn subagent_removed(id: &str) -> SessionEventKind {
    SessionEventKind::SubagentsUpdated { changed: Vec::new(), removed: vec![id.to_owned()], resync: false }
}

/// The reasoning control for the current thinking level. `levels` are the ones the model offers.
pub(crate) fn reasoning_controls(level: &str, levels: &[String]) -> SessionEventKind {
    let mut names: Vec<&str> = levels.iter().map(String::as_str).collect();
    if !names.contains(&level) {
        names.push(level);
    }
    let choices = names
        .into_iter()
        .map(|n| ControlChoice { value: n.to_owned(), name: n.to_owned(), description: None, group: None })
        .collect();
    SessionEventKind::ControlsChanged(SessionControls {
        options: vec![ControlOption {
            id: REASONING_CONTROL_ID.to_owned(),
            name: "Reasoning".to_owned(),
            description: None,
            kind: ControlKind::Reasoning,
            source: ControlSource::Native,
            value: ControlValue::Select(level.to_owned()),
            choices,
        }],
    })
}
