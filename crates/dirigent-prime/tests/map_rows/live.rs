//! Rows: own prompt, user echo, `agent_start`/`agent_end`, text and thinking chunks, errors, retries.

use dirigent_prime::map::{MapState, own_prompt};
use dirigent_types::{MessageId, NoticeLevel, SessionEventKind, SessionState, StopReason, TranscriptItem};
use serde_json::json;

use super::common::{asst, msg, notices, run, st, text_block, update, user};

fn chunk(id: &str, text: &str) -> SessionEventKind {
    SessionEventKind::AgentMessageChunk { id: MessageId::new(id), text: text.to_owned() }
}

fn delta(kind: &str, text: &str) -> serde_json::Value {
    json!({"type": "message_update", "message": asst(&text_block(text), 1),
           "assistantMessageEvent": {"type": kind, "contentIndex": 0, "delta": text}})
}

#[test]
fn row_own_prompt_gives_user_message_then_running() {
    let mut s = st();
    let out = own_prompt(&mut s, "hello");
    assert_eq!(out.len(), 2);
    assert!(matches!(&out[0], SessionEventKind::ItemAdded(TranscriptItem::UserMessage { id, text, .. })
        if id.0 == "prime:s:u1" && text == "hello"));
    assert_eq!(out[1], SessionEventKind::StateChanged(SessionState::Running));
}

#[test]
fn row_user_echo_of_own_prompt_is_suppressed_once() {
    let mut s = st();
    own_prompt(&mut s, "hello");
    assert!(run(&mut s, &msg("message_start", &user("hello", 5))).is_empty());
    // The FIFO entry is spent: the same text from elsewhere is a new message.
    assert_eq!(run(&mut s, &msg("message_start", &user("hello", 6))).len(), 1);
}

#[test]
fn row_user_with_other_text_is_emitted() {
    let mut s = st();
    own_prompt(&mut s, "mine");
    let out = run(&mut s, &msg("message_start", &user("from a heartbeat", 5)));
    assert!(matches!(&out[..], [SessionEventKind::ItemAdded(TranscriptItem::UserMessage { text, .. })]
        if text == "from a heartbeat"));
}

#[test]
fn row_agent_start_while_idle_gives_running_and_not_twice() {
    let mut s = st();
    let out = run(&mut s, &json!({"type": "agent_start"}));
    assert_eq!(out, vec![SessionEventKind::StateChanged(SessionState::Running)]);
    assert!(run(&mut s, &json!({"type": "agent_start"})).is_empty());
}

#[test]
fn row_agent_start_after_own_prompt_adds_nothing() {
    let mut s = st();
    own_prompt(&mut s, "go");
    assert!(run(&mut s, &json!({"type": "agent_start"})).is_empty());
}

#[test]
fn row_text_delta_becomes_a_chunk_with_the_block_index_id() {
    let mut s = st();
    assert_eq!(run(&mut s, &delta("text_delta", "he")), vec![chunk("prime:s:m1.0", "he")]);
    assert_eq!(run(&mut s, &delta("text_delta", "hello")), vec![chunk("prime:s:m1.0", "llo")]);
}

#[test]
fn row_thinking_delta_becomes_a_thought_chunk() {
    let mut s = st();
    let content = json!([{"type": "thinking", "thinking": "hm"}, {"type": "text", "text": "ok"}]);
    let out = run(&mut s, &update(&content));
    assert_eq!(out.len(), 2);
    assert_eq!(
        out[0],
        SessionEventKind::ThoughtChunk { id: MessageId::new("prime:s:m1.0"), text: "hm".into() }
    );
    assert_eq!(out[1], chunk("prime:s:m1.1", "ok"));
}

#[test]
fn row_update_without_delta_recovers_missed_text() {
    let mut s = st();
    run(&mut s, &update(&text_block("ab")));
    let out = run(&mut s, &update(&text_block("abcd")));
    assert_eq!(out, vec![chunk("prime:s:m1.0", "cd")]);
}

#[test]
fn row_message_end_flushes_the_rest_exactly_once() {
    let mut s = st();
    run(&mut s, &update(&text_block("ab")));
    let end = msg("message_end", &asst(&text_block("abcdef"), 2));
    assert_eq!(run(&mut s, &end), vec![chunk("prime:s:m1.0", "cdef")]);
    // The next message starts a new ordinal; the ended one is not re-emitted.
    assert_eq!(run(&mut s, &update(&text_block("x"))), vec![chunk("prime:s:m2.0", "x")]);
}

#[test]
fn row_scripted_text_without_updates_is_emitted_at_message_end() {
    let mut s = st();
    let out = run(&mut s, &msg("message_end", &asst(&json!("whole answer"), 2)));
    assert_eq!(out, vec![chunk("prime:s:m1.0", "whole answer")]);
}

#[test]
fn row_non_prefix_change_emits_nothing_and_keeps_the_shown_text() {
    let mut s = st();
    run(&mut s, &update(&text_block("abc")));
    assert!(run(&mut s, &update(&text_block("xyz"))).is_empty());
    assert!(run(&mut s, &update(&text_block("xyz!"))).is_empty());
    // Text that continues the original is still recovered.
    assert_eq!(run(&mut s, &update(&text_block("abcd"))), vec![chunk("prime:s:m1.0", "d")]);
}

#[test]
fn row_toolcall_blocks_in_updates_emit_nothing() {
    let mut s = st();
    let call = json!([{"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": "ls"}}]);
    assert!(run(&mut s, &update(&call)).is_empty());
}

#[test]
fn row_assistant_error_message_becomes_an_error_notice() {
    let mut s = st();
    let mut m = asst(&json!([]), 3);
    m["errorMessage"] = json!("provider exploded");
    m["stopReason"] = json!("error");
    let out = run(&mut s, &msg("message_end", &m));
    assert_eq!(notices(&out), vec![(NoticeLevel::Error, "provider exploded".to_owned())]);
}

fn end_with(stop: Option<&str>, aborted: bool) -> StopReason {
    let mut s = MapState::new("s");
    if let Some(stop) = stop {
        let mut m = asst(&text_block("x"), 2);
        m["stopReason"] = json!(stop);
        run(&mut s, &msg("message_end", &m));
    }
    let out = run(&mut s, &json!({"type": "agent_end", "aborted": aborted}));
    assert_eq!(out[1], SessionEventKind::StateChanged(SessionState::Idle));
    match &out[0] {
        SessionEventKind::TurnEnded { stop_reason } => stop_reason.clone(),
        other => panic!("expected TurnEnded, got {other:?}"),
    }
}

#[test]
fn row_agent_end_stop_reason_table() {
    assert_eq!(end_with(Some("stop"), false), StopReason::EndTurn);
    assert_eq!(end_with(Some("toolUse"), false), StopReason::EndTurn);
    assert_eq!(end_with(Some("length"), false), StopReason::MaxTokens);
    assert_eq!(end_with(Some("error"), false), StopReason::Other("error".to_owned()));
    assert_eq!(end_with(Some("aborted"), false), StopReason::Cancelled);
    assert_eq!(end_with(Some("stop"), true), StopReason::Cancelled, "agent_end{{aborted}} wins");
    assert_eq!(end_with(None, false), StopReason::EndTurn);
}

#[test]
fn row_two_agent_pairs_after_one_prompt_give_two_turn_ends() {
    let mut s = st();
    own_prompt(&mut s, "go");
    let mut all = Vec::new();
    for _ in 0..2 {
        all.extend(run(&mut s, &json!({"type": "agent_start"})));
        all.extend(run(&mut s, &json!({"type": "agent_end"})));
    }
    let ends = all.iter().filter(|e| matches!(e, SessionEventKind::TurnEnded { .. })).count();
    assert_eq!(ends, 2);
    // The second pair starts agent-initiated, so it is announced as Running again.
    let runs = all.iter().filter(|e| **e == SessionEventKind::StateChanged(SessionState::Running)).count();
    assert_eq!(runs, 1);
}

#[test]
fn row_stop_reason_is_forgotten_after_the_turn() {
    let mut s = st();
    let mut m = asst(&text_block("x"), 2);
    m["stopReason"] = json!("length");
    run(&mut s, &msg("message_end", &m));
    run(&mut s, &json!({"type": "agent_end"}));
    let out = run(&mut s, &json!({"type": "agent_end"}));
    assert_eq!(out[0], SessionEventKind::TurnEnded { stop_reason: StopReason::EndTurn });
}

#[test]
fn row_auto_retry_start_is_a_warning_and_failed_end_an_error() {
    let mut s = st();
    let out =
        run(&mut s, &json!({"type": "auto_retry_start", "attempt": 1, "maxAttempts": 3, "delayMs": 2000}));
    assert_eq!(notices(&out), vec![(NoticeLevel::Warning, "retry 1/3 in 2000 ms".to_owned())]);
    let out = run(&mut s, &json!({"type": "auto_retry_end", "success": false, "finalError": "gave up"}));
    assert_eq!(notices(&out), vec![(NoticeLevel::Error, "gave up".to_owned())]);
    assert!(run(&mut s, &json!({"type": "auto_retry_end", "success": true})).is_empty());
}

#[test]
fn row_unknown_and_turn_events_are_ignored() {
    let mut s = st();
    for e in [
        json!({"type": "turn_start"}),
        json!({"type": "turn_end"}),
        json!({"type": "from_the_future"}),
        json!({}),
    ] {
        assert!(run(&mut s, &e).is_empty());
    }
}
