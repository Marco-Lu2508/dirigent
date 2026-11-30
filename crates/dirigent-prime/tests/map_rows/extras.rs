//! Rows of table 2.4: goal, autonomy, notes, sub-agents, compaction, refinement, reasoning.

use dirigent_prime::map::{refine_started, subagent_removed};
use dirigent_types::{
    CompactionReason, CompactionStatus, ControlValue, GoalStatus, RefinementStatus, SessionEventKind,
    SubagentStatus, TranscriptItem,
};
use serde_json::{Value, json};

use super::common::{run, st};

fn compaction(events: &[SessionEventKind]) -> dirigent_types::Compaction {
    match events {
        [SessionEventKind::ItemAdded(TranscriptItem::Compaction(c))] => c.clone(),
        other => panic!("expected one compaction item, got {other:?}"),
    }
}

fn custom(kind: &str, content: &str, display: bool, details: &Value) -> Value {
    json!({"type": "message_start", "message": {"role": "custom", "customType": kind, "content": content,
        "display": display, "details": details, "timestamp": 7}})
}

fn note(kind: &str, text: &str) -> SessionEventKind {
    SessionEventKind::ItemAdded(TranscriptItem::AgentNote { kind: kind.to_owned(), text: text.to_owned() })
}

#[test]
fn row_goal_update_maps_every_field_including_elapsed_time() {
    let mut s = st();
    let goal = json!({"active": true, "status": "active", "goalId": "g1", "objective": "ship it", "tokenBudget": 5000,
        "tokensUsed": 120, "timeUsedSeconds": 42, "continuationsUsed": 3, "lastReason": "r"});
    let out = run(&mut s, &json!({"type": "goal_update", "goal": goal}));
    let [SessionEventKind::GoalUpdated(Some(g))] = &out[..] else { panic!("goal: {out:?}") };
    assert_eq!(
        (g.id.as_deref(), g.objective.as_str(), g.status),
        (Some("g1"), "ship it", GoalStatus::Active)
    );
    assert_eq!(
        (g.token_budget, g.tokens_used, g.time_used_seconds, g.continuations_used),
        (Some(5000), 120, 42, 3)
    );
    assert_eq!(g.last_reason.as_deref(), Some("r"));
}

#[test]
fn row_goal_idle_without_objective_clears_the_goal() {
    let mut s = st();
    let out = run(&mut s, &json!({"type": "goal_update", "goal": {"status": "idle", "active": false}}));
    assert_eq!(out, vec![SessionEventKind::GoalUpdated(None)]);
}

#[test]
fn row_goal_status_names_and_unknown_status() {
    for (wire, status) in [
        ("paused", GoalStatus::Paused),
        ("budget_limited", GoalStatus::BudgetLimited),
        ("complete", GoalStatus::Complete),
        ("error", GoalStatus::Error),
        ("brand_new", GoalStatus::Other),
    ] {
        let mut s = st();
        let out = run(&mut s, &json!({"type": "goal_update", "goal": {"status": wire, "objective": "o"}}));
        assert!(matches!(&out[..], [SessionEventKind::GoalUpdated(Some(g))] if g.status == status), "{wire}");
    }
}

#[test]
fn row_autonomous_status_gives_autonomy_info_and_a_note() {
    let mut s = st();
    let details = json!({"enabled": true, "continuationsUsed": 1, "turnsUsed": 2, "tokensUsed": 3,
        "limits": {"maxContinuations": 5, "maxTurns": 9_007_199_254_740_991_u64, "maxTokens": 9_007_199_254_740_991_u64,
                   "timeoutMs": 60000},
        "gates": {"commands": ["cargo test"], "maxRetries": 2}, "lastGateFailure": "red"});
    let out = run(&mut s, &custom("autonomous_status", "Autonomy on", true, &details));
    assert_eq!(out.len(), 2);
    let SessionEventKind::AutonomyUpdated(a) = &out[0] else { panic!("autonomy first: {out:?}") };
    assert!(a.enabled);
    assert_eq!((a.continuations_used, a.turns_used, a.tokens_used), (1, 2, 3));
    assert_eq!(a.limits.max_continuations, Some(5));
    assert_eq!(a.limits.max_turns, None, "the unlimited sentinel becomes None");
    assert_eq!(a.limits.max_tokens, None);
    assert_eq!(a.limits.timeout_ms, Some(60000));
    assert_eq!(a.gates, vec!["cargo test".to_owned()]);
    assert_eq!(a.last_gate_failure.as_deref(), Some("red"));
    assert_eq!(out[1], note("autonomous_status", "Autonomy on"));
}

#[test]
fn row_autonomous_status_without_display_still_updates_the_info() {
    let mut s = st();
    let out = run(&mut s, &custom("autonomous_status", "x", false, &json!({"enabled": false})));
    assert!(
        matches!(&out[..], [SessionEventKind::AutonomyUpdated(a)] if !a.enabled && a.limits.max_turns.is_none())
    );
}

#[test]
fn row_displayed_custom_rows_become_agent_notes_hidden_ones_nothing() {
    let mut s = st();
    for kind in [
        "session_slash_command",
        "session_slash_command_result",
        "goal_context",
        "ipython_sent_agent_message",
    ] {
        assert_eq!(
            run(&mut s, &custom(kind, "text", true, &Value::Null)),
            vec![note(kind, "text")],
            "{kind}"
        );
    }
    assert!(run(&mut s, &custom("goal_context", "text", false, &Value::Null)).is_empty());
}

#[test]
fn row_custom_message_end_does_not_repeat_the_note() {
    let mut s = st();
    let mut end = custom("session_slash_command", "/goal x", true, &Value::Null);
    end["type"] = json!("message_end");
    assert!(run(&mut s, &end).is_empty());
}

#[test]
fn row_branch_summary_becomes_a_note() {
    let mut s = st();
    let m = json!({"role": "branchSummary", "summary": "went left", "timestamp": 3});
    let out = run(&mut s, &json!({"type": "message_start", "message": m}));
    assert_eq!(out, vec![note("branch_summary", "went left")]);
}

#[test]
fn row_rlm_child_update_upserts_a_subagent() {
    let mut s = st();
    let child = json!({"id": "k1", "activeSessionId": "w9", "label": "search", "status": "running", "durationMs": 1500,
        "parentId": "k0", "answerPreview": "so far"});
    let out = run(&mut s, &json!({"type": "rlm_child_update", "child": child}));
    let [SessionEventKind::SubagentsUpdated { changed, removed, resync }] = &out[..] else {
        panic!("one: {out:?}")
    };
    assert!(removed.is_empty() && !resync);
    let c = &changed[0];
    assert_eq!((c.id.as_str(), c.name.as_str(), c.parent_id.as_deref()), ("k1", "search", Some("k0")));
    assert_eq!(
        (c.status, c.duration_ms, c.handle.as_deref()),
        (SubagentStatus::Running, Some(1500), Some("w9"))
    );
    assert_eq!(c.answer_preview.as_deref(), Some("so far"));
}

#[test]
fn row_subagent_status_maps_one_to_one() {
    for (wire, status) in [
        ("done", SubagentStatus::Done),
        ("error", SubagentStatus::Error),
        ("cancelled", SubagentStatus::Cancelled),
        ("weird", SubagentStatus::Other),
    ] {
        let mut s = st();
        let child = json!({"id": "k", "status": wire});
        let out = run(&mut s, &json!({"type": "rlm_child_update", "child": child}));
        assert!(
            matches!(&out[..], [SessionEventKind::SubagentsUpdated { changed, .. }] if changed[0].status == status)
        );
    }
}

#[test]
fn row_deleted_subagent_is_removed() {
    assert_eq!(
        subagent_removed("k1"),
        SessionEventKind::SubagentsUpdated { changed: vec![], removed: vec!["k1".to_owned()], resync: false }
    );
}

#[test]
fn row_compaction_start_then_end_updates_one_item() {
    let mut s = st();
    let start = compaction(&run(&mut s, &json!({"type": "compaction_start", "reason": "threshold"})));
    assert_eq!((start.id.0.as_str(), start.status), ("prime:s:c1", CompactionStatus::InProgress));
    assert_eq!(start.reason, Some(CompactionReason::Threshold));
    let end = json!({"type": "compaction_end", "reason": "threshold", "aborted": false, "tokensBefore": 9000,
        "summary": "we did things"});
    let done = compaction(&run(&mut s, &end));
    assert_eq!((done.id, done.status), (start.id, CompactionStatus::Completed));
    assert_eq!((done.summary.as_deref(), done.tokens_before), (Some("we did things"), Some(9000)));
}

#[test]
fn row_compaction_summary_deltas_fill_in_a_missing_summary() {
    let mut s = st();
    run(&mut s, &json!({"type": "compaction_start", "reason": "manual"}));
    run(&mut s, &json!({"type": "compaction_summary_delta", "delta": "part one, "}));
    run(&mut s, &json!({"type": "compaction_summary_delta", "delta": "part two"}));
    let done =
        compaction(&run(&mut s, &json!({"type": "compaction_end", "reason": "manual", "aborted": false})));
    assert_eq!(done.summary.as_deref(), Some("part one, part two"));
    assert_eq!(done.reason, Some(CompactionReason::Manual));
}

#[test]
fn row_compaction_aborted_and_failed() {
    let mut s = st();
    run(&mut s, &json!({"type": "compaction_start", "reason": "overflow"}));
    let c =
        compaction(&run(&mut s, &json!({"type": "compaction_end", "reason": "overflow", "aborted": true})));
    assert_eq!(c.status, CompactionStatus::Cancelled);
    run(&mut s, &json!({"type": "compaction_start", "reason": "manual"}));
    let end = json!({"type": "compaction_end", "reason": "manual", "aborted": false, "errorMessage": "too short",
        "willRetry": true});
    let c = compaction(&run(&mut s, &end));
    assert_eq!(
        (c.status, c.error.as_deref(), c.will_retry),
        (CompactionStatus::Failed, Some("too short"), true)
    );
    assert_eq!(c.summary, None, "a failed compaction has no summary");
}

#[test]
fn row_refine_accepted_complete_and_failed() {
    let mut s = st();
    assert!(
        matches!(refine_started(), SessionEventKind::RefinementUpdated(r) if r.status == RefinementStatus::Running)
    );
    let done =
        run(&mut s, &json!({"type": "refine_complete", "result": {"id": "r", "summary": "tightened"}}));
    assert!(matches!(&done[..], [SessionEventKind::RefinementUpdated(r)]
        if r.status == RefinementStatus::Complete && r.summary.as_deref() == Some("tightened")));
    let failed = run(&mut s, &json!({"type": "refine_failed", "error": "nope"}));
    assert!(matches!(&failed[..], [SessionEventKind::RefinementUpdated(r)]
        if r.status == RefinementStatus::Failed && r.error.as_deref() == Some("nope")));
}

#[test]
fn row_thinking_level_changed_updates_the_reasoning_control() {
    let mut s = st();
    let out = run(&mut s, &json!({"type": "thinking_level_changed", "level": "high"}));
    let [SessionEventKind::ControlsChanged(c)] = &out[..] else { panic!("controls: {out:?}") };
    let opt = c.get("reasoning").expect("reasoning control");
    assert_eq!(opt.value, ControlValue::Select("high".to_owned()));
    assert!(opt.choices.iter().any(|x| x.value == "high"), "the current value is always a choice");
}
