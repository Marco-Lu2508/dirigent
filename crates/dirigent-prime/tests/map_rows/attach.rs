//! Catch-up rows: attach with and without overlap, streaming, malformed messages, snapshot message kinds.

use dirigent_prime::map::{
    AgentFrame, MapState, SnapshotWire, binding, map_agent_frame, map_attach, own_prompt,
};
use dirigent_prime::wire::ReplayInfo;
use dirigent_types::{
    AgentEventKind, CompactionStatus, ControlValue, NoticeLevel, SessionEventKind, SessionState, StopReason,
    ToolCallStatus, TranscriptItem,
};
use serde_json::{Value, json};

use super::common::{asst, msg, notices, run, st, text_block, user};

fn snap(messages: &[Value]) -> SnapshotWire {
    serde_json::from_value(json!({"messages": messages, "state": {"isStreaming": false}})).expect("snapshot")
}

fn partial() -> ReplayInfo {
    ReplayInfo { status: "partial".to_owned(), ..ReplayInfo::default() }
}

fn items(events: &[SessionEventKind]) -> Vec<&TranscriptItem> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEventKind::ItemAdded(i) => Some(i),
            SessionEventKind::TranscriptReplaced { items } => items.first(),
            _ => None,
        })
        .collect()
}

fn replaced(events: &[SessionEventKind]) -> Vec<TranscriptItem> {
    events
        .iter()
        .find_map(|e| match e {
            SessionEventKind::TranscriptReplaced { items } => Some(items.clone()),
            _ => None,
        })
        .expect("a TranscriptReplaced event")
}

fn tool_call_message() -> Value {
    asst(
        &json!([{"type": "text", "text": "looking"},
        {"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": "ls"}}]),
        20,
    )
}

#[test]
fn row_attach_with_overlap_emits_only_newer_messages() {
    let mut s = st();
    own_prompt(&mut s, "first");
    run(&mut s, &msg("message_end", &user("first", 10)));
    run(&mut s, &msg("message_end", &asst(&text_block("one"), 20)));
    let m =
        [user("first", 10), asst(&text_block("one"), 20), user("second", 30), asst(&text_block("two"), 40)];
    let out = map_attach(&mut s, &snap(&m), &partial());
    assert!(!out.iter().any(|e| matches!(e, SessionEventKind::TranscriptReplaced { .. })));
    let got = items(&out);
    assert_eq!(got.len(), 2);
    assert!(
        matches!(got[0], TranscriptItem::UserMessage { id, text, .. } if id.0 == "prime:s:u2" && text == "second")
    );
    assert!(
        matches!(got[1], TranscriptItem::AgentMessage { id, text } if id.0 == "prime:s:m2.0" && text == "two")
    );
}

#[test]
fn row_attach_without_overlap_replaces_the_transcript() {
    let mut s = st();
    let result = json!({"role": "toolResult", "toolCallId": "c1", "toolName": "bash", "isError": false,
        "content": [{"type": "text", "text": "a.txt"}], "timestamp": 21});
    let m = [user("hi", 10), tool_call_message(), result];
    let out = map_attach(&mut s, &snap(&m), &partial());
    let got = replaced(&out);
    assert_eq!(got.len(), 3);
    assert!(matches!(&got[0], TranscriptItem::UserMessage { id, .. } if id.0 == "prime:s:u1"));
    assert!(
        matches!(&got[1], TranscriptItem::AgentMessage { id, text } if id.0 == "prime:s:m1.0" && text == "looking")
    );
    let TranscriptItem::ToolCall(call) = &got[2] else { panic!("tool call") };
    assert_eq!(call.status, ToolCallStatus::Completed, "the tool result is folded into the call");
    assert_eq!(call.raw_input, Some(json!({"command": "ls"})));
    assert_eq!(call.title, "ls");
}

#[test]
fn row_snapshot_tool_call_without_result_stays_pending_and_failed_result_fails() {
    let mut s = st();
    let got = replaced(&map_attach(&mut s, &snap(&[tool_call_message()]), &partial()));
    assert!(matches!(&got[1], TranscriptItem::ToolCall(c) if c.status == ToolCallStatus::Pending));
    let bad =
        json!({"role": "toolResult", "toolCallId": "c1", "isError": true, "content": "no", "timestamp": 21});
    let got = replaced(&map_attach(&mut st(), &snap(&[tool_call_message(), bad]), &partial()));
    assert!(matches!(&got[1], TranscriptItem::ToolCall(c) if c.status == ToolCallStatus::Failed));
}

#[test]
fn row_attach_overlap_emits_tool_results_as_updates() {
    let mut s = st();
    run(&mut s, &msg("message_end", &asst(&text_block("one"), 20)));
    let result = json!({"role": "toolResult", "toolCallId": "c0", "isError": false, "content": "done", "timestamp": 30});
    let out = map_attach(&mut s, &snap(&[asst(&text_block("one"), 20), result]), &partial());
    assert!(
        matches!(&out[0], SessionEventKind::ToolCallUpdated(u) if u.id.0 == "c0" && u.status == Some(ToolCallStatus::Completed))
    );
}

#[test]
fn row_attach_is_streaming_gives_running() {
    let mut s = st();
    let snapshot: SnapshotWire = serde_json::from_value(json!({"state": {"isStreaming": true}})).unwrap();
    let out = map_attach(&mut s, &snapshot, &partial());
    assert!(out.contains(&SessionEventKind::StateChanged(SessionState::Running)));
    let again = map_attach(&mut s, &snapshot, &partial());
    assert!(!again.contains(&SessionEventKind::StateChanged(SessionState::Running)), "already running");
}

#[test]
fn row_attach_streaming_also_via_summary_flag_and_with_complete_replay() {
    let snapshot: SnapshotWire = serde_json::from_value(json!({"summary": {"isStreaming": true}})).unwrap();
    let complete = ReplayInfo { status: "complete".to_owned(), ..ReplayInfo::default() };
    let out = map_attach(&mut st(), &snapshot, &complete);
    assert!(out.contains(&SessionEventKind::StateChanged(SessionState::Running)));
}

#[test]
fn row_attach_with_complete_replay_emits_no_transcript_items() {
    let mut s = st();
    let complete = ReplayInfo { status: "complete".to_owned(), ..ReplayInfo::default() };
    let out = map_attach(&mut s, &snap(&[user("x", 1)]), &complete);
    assert!(items(&out).is_empty());
    assert!(!out.iter().any(|e| matches!(e, SessionEventKind::TranscriptReplaced { .. })));
}

#[test]
fn row_malformed_message_gives_one_warning_and_the_rest_is_mapped() {
    let mut s = st();
    let m = [user("before", 10), json!(42), user("after", 11)];
    let got = replaced(&map_attach(&mut s, &snap(&m), &partial()));
    assert_eq!(got.len(), 3);
    let warnings: Vec<_> = got
        .iter()
        .filter(|i| matches!(i, TranscriptItem::Notice { level: NoticeLevel::Warning, .. }))
        .collect();
    assert_eq!(warnings.len(), 1);
    assert!(matches!(&got[2], TranscriptItem::UserMessage { text, .. } if text == "after"));
}

#[test]
fn row_malformed_message_with_overlap_warns_as_an_item() {
    let mut s = st();
    run(&mut s, &msg("message_end", &asst(&text_block("one"), 20)));
    let m = [asst(&text_block("one"), 20), json!({"content": "no role"}), user("new", 30)];
    let out = map_attach(&mut s, &snap(&m), &partial());
    assert_eq!(notices(&out).len(), 1);
    assert_eq!(items(&out).len(), 2);
}

#[test]
fn row_compaction_summary_message_becomes_a_completed_compaction() {
    let m =
        json!({"role": "compactionSummary", "summary": "earlier work", "tokensBefore": 7000, "timestamp": 5});
    let got = replaced(&map_attach(&mut st(), &snap(&[m]), &partial()));
    let TranscriptItem::Compaction(c) = &got[0] else { panic!("compaction: {got:?}") };
    assert_eq!((c.id.0.as_str(), c.status), ("prime:s:c1", CompactionStatus::Completed));
    assert_eq!((c.summary.as_deref(), c.tokens_before), (Some("earlier work"), Some(7000)));
}

#[test]
fn row_bash_execution_message_becomes_a_finished_execute_call() {
    let ok =
        json!({"role": "bashExecution", "command": "ls", "output": "a.txt", "exitCode": 0, "timestamp": 5});
    let bad =
        json!({"role": "bashExecution", "command": "false", "output": "", "exitCode": 1, "timestamp": 6});
    let got = replaced(&map_attach(&mut st(), &snap(&[ok, bad]), &partial()));
    let (TranscriptItem::ToolCall(a), TranscriptItem::ToolCall(b)) = (&got[0], &got[1]) else {
        panic!("calls")
    };
    assert_eq!((a.status, a.title.as_str()), (ToolCallStatus::Completed, "ls"));
    assert_eq!(b.status, ToolCallStatus::Failed);
    assert_ne!(a.id, b.id);
}

#[test]
fn row_snapshot_custom_rows_notes_autonomy_and_unknown_roles() {
    let note = json!({"role": "custom", "customType": "goal_context", "content": "ctx", "display": true, "timestamp": 1});
    let hidden =
        json!({"role": "custom", "customType": "x", "content": "h", "display": false, "timestamp": 2});
    let auto = json!({"role": "custom", "customType": "autonomous_status", "content": "on", "display": false,
        "details": {"enabled": true, "limits": {"maxTurns": 3}}, "timestamp": 3});
    let alien = json!({"role": "hologram", "content": "?", "timestamp": 4});
    let out = map_attach(&mut st(), &snap(&[note, hidden, auto, alien]), &partial());
    let got = replaced(&out);
    assert_eq!(got.len(), 1, "one visible note; hidden and unknown rows are skipped");
    assert!(
        matches!(&got[0], TranscriptItem::AgentNote { kind, text } if kind == "goal_context" && text == "ctx")
    );
    assert!(out.iter().any(
        |e| matches!(e, SessionEventKind::AutonomyUpdated(a) if a.enabled && a.limits.max_turns == Some(3))
    ));
}

#[test]
fn row_windowed_snapshot_without_overlap_says_earlier_messages_are_missing() {
    let snapshot: SnapshotWire =
        serde_json::from_value(json!({"messages": [user("late", 9)], "historyBeforeEntryId": "e1"})).unwrap();
    let got = replaced(&map_attach(&mut st(), &snapshot, &partial()));
    assert!(matches!(&got[0], TranscriptItem::Notice { level: NoticeLevel::Info, .. }));
    assert_eq!(got.len(), 2);
}

#[test]
fn row_snapshot_state_goal_controls_and_children() {
    let snapshot: SnapshotWire = serde_json::from_value(json!({
        "state": {"thinkingLevel": "high", "availableThinkingLevels": ["off", "high"],
                  "goal": {"status": "active", "objective": "o", "timeUsedSeconds": 90, "tokensUsed": 5}},
        "children": [{"id": "k1", "status": "running", "label": "l"}, {"status": 3}]}))
    .unwrap();
    let out = map_attach(&mut st(), &snapshot, &partial());
    assert!(
        out.iter().any(|e| matches!(e, SessionEventKind::GoalUpdated(Some(g)) if g.time_used_seconds == 90))
    );
    let controls = out.iter().find_map(|e| match e {
        SessionEventKind::ControlsChanged(c) => Some(c.clone()),
        _ => None,
    });
    let option = controls.expect("controls").get("reasoning").cloned().expect("reasoning");
    assert_eq!(option.value, ControlValue::Select("high".to_owned()));
    assert_eq!(option.choices.len(), 2);
    assert!(out.iter().any(|e| matches!(e, SessionEventKind::SubagentsUpdated { changed, resync: true, .. } if changed.len() == 1)));
}

#[test]
fn row_thinking_level_change_after_attach_uses_the_attached_levels() {
    let mut s = st();
    let snapshot: SnapshotWire =
        serde_json::from_value(json!({"state": {"availableThinkingLevels": ["off", "low", "high"]}}))
            .unwrap();
    map_attach(&mut s, &snapshot, &partial());
    let out = run(&mut s, &json!({"type": "thinking_level_changed", "level": "low"}));
    let [SessionEventKind::ControlsChanged(c)] = &out[..] else { panic!("controls") };
    assert_eq!(c.get("reasoning").map(|o| o.choices.len()), Some(3));
}

#[test]
fn row_reattach_after_the_agent_stopped_while_away_ends_the_turn() {
    let mut s = st();
    own_prompt(&mut s, "go");
    let out = map_attach(
        &mut s,
        &snap(&[]),
        &ReplayInfo { status: "complete".to_owned(), ..ReplayInfo::default() },
    );
    assert!(
        out.contains(&SessionEventKind::TurnEnded {
            stop_reason: StopReason::Other("reattached".to_owned())
        })
    );
    assert!(out.contains(&SessionEventKind::StateChanged(SessionState::Idle)));
}

#[test]
fn ids_and_cursors_are_deterministic_and_round_trip() {
    let m = [user("a", 1), asst(&text_block("b"), 2)];
    let a = map_attach(&mut st(), &snap(&m), &partial());
    let b = map_attach(&mut st(), &snap(&m), &partial());
    assert_eq!(a, b);
    let mut s = st();
    map_attach(&mut s, &snap(&m), &partial());
    let cursor = s.cursor();
    let restored = MapState::from_cursor("s", &cursor);
    assert_eq!(restored.cursor(), cursor);
    // A restored state continues the ordinals instead of reusing ids.
    let mut restored = restored;
    let out = run(&mut restored, &msg("message_end", &asst(&text_block("c"), 3)));
    assert!(matches!(&out[0], SessionEventKind::AgentMessageChunk { id, .. } if id.0 == "prime:s:m2.0"));
    assert_eq!(MapState::from_cursor("s", "not json").cursor(), MapState::new("s").cursor());
}

#[test]
fn binding_carries_the_handle_resume_path_and_cursor() {
    let s = st();
    let b = binding(&s, "worker1", Some("/x/s.jsonl"));
    assert_eq!(b.agent_session_id, "s");
    assert_eq!((b.handle.as_deref(), b.resume_path.as_deref()), (Some("worker1"), Some("/x/s.jsonl")));
    assert_eq!(b.cursor, Some(s.cursor()));
}

#[test]
fn agent_frames_map_to_agent_events() {
    use dirigent_prime::wire::inbound::RosterUpdate;
    use dirigent_prime::wire::{Hello, RosterEntryWire};
    let hello = Hello { app_version: Some("0.10.5".to_owned()), ..Hello::default() };
    assert!(matches!(map_agent_frame(&AgentFrame::Hello(hello)),
        Some(AgentEventKind::Status(s)) if s.connected && s.version.as_deref() == Some("0.10.5")));
    let row =
        RosterEntryWire { agent_id: "a1".into(), status: "running".into(), ..RosterEntryWire::default() };
    let update = RosterUpdate { changed: vec![row], removed: vec!["gone".into()], resync: true };
    assert!(matches!(map_agent_frame(&AgentFrame::Roster(update)),
        Some(AgentEventKind::RosterUpdated { changed, removed, resync: true }) if changed[0].key == "a1" && removed == ["gone"]));
    assert_eq!(map_agent_frame(&AgentFrame::HeartbeatsChanged), Some(AgentEventKind::SchedulesChanged));
    assert_eq!(map_agent_frame(&AgentFrame::ModelCatalogChanged), Some(AgentEventKind::ModelCatalogChanged));
}
