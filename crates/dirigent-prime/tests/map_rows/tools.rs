//! Rows: tool calls (start, update, end) and user bash runs.

use dirigent_types::{SessionEventKind, ToolCall, ToolCallStatus, ToolContent, ToolKind, TranscriptItem};
use serde_json::json;

use super::common::{asst, run, st, update};

fn started(name: &str, args: &serde_json::Value) -> ToolCall {
    let mut s = st();
    let out = run(
        &mut s,
        &json!({"type": "tool_execution_start", "toolCallId": "c1", "toolName": name, "args": args}),
    );
    match out.into_iter().next() {
        Some(SessionEventKind::ItemAdded(TranscriptItem::ToolCall(call))) => call,
        other => panic!("expected a tool call item, got {other:?}"),
    }
}

fn text(t: &str) -> Vec<ToolContent> {
    vec![ToolContent::Text { text: t.to_owned() }]
}

#[test]
fn row_tool_start_carries_args_title_kind_and_in_progress() {
    let call = started("bash", &json!({"command": "ls -l"}));
    assert_eq!(call.id.0, "c1");
    assert_eq!(call.title, "ls -l");
    assert_eq!(call.kind, ToolKind::Execute);
    assert_eq!(call.status, ToolCallStatus::InProgress);
    assert_eq!(call.raw_input, Some(json!({"command": "ls -l"})));
}

#[test]
fn row_tool_kinds_follow_the_adapter_table() {
    for (name, kind) in [
        ("python_repl", ToolKind::Execute),
        ("python", ToolKind::Execute),
        ("ipython", ToolKind::Execute),
        ("bash", ToolKind::Execute),
        ("read", ToolKind::Read),
        ("edit", ToolKind::Edit),
        ("write", ToolKind::Edit),
        ("web_fetch", ToolKind::Other),
    ] {
        assert_eq!(started(name, &json!({})).kind, kind, "{name}");
    }
}

#[test]
fn row_tool_title_is_command_then_path_then_name_cut_at_120() {
    assert_eq!(started("read", &json!({"path": "src/lib.rs"})).title, "src/lib.rs");
    assert_eq!(started("read", &json!({"path": "p", "command": "c"})).title, "c");
    assert_eq!(started("grep", &json!({})).title, "grep");
    assert_eq!(started("bash", &json!({"command": "x".repeat(300)})).title.chars().count(), 120);
}

#[test]
fn row_tool_start_without_args_uses_those_of_the_announcing_message() {
    let mut s = st();
    let content = json!([{"type": "toolCall", "id": "c1", "name": "read", "arguments": {"path": "a.rs"}}]);
    run(&mut s, &update(&content));
    let out = run(&mut s, &json!({"type": "tool_execution_start", "toolCallId": "c1", "toolName": "read"}));
    let Some(SessionEventKind::ItemAdded(TranscriptItem::ToolCall(call))) = out.into_iter().next() else {
        panic!("tool call item");
    };
    assert_eq!(call.raw_input, Some(json!({"path": "a.rs"})));
    assert_eq!(call.title, "a.rs");
}

#[test]
fn row_tool_update_carries_the_partial_text() {
    let mut s = st();
    let partial = json!({"content": [{"type": "text", "text": "par"}]});
    let out =
        run(&mut s, &json!({"type": "tool_execution_update", "toolCallId": "c1", "partialResult": partial}));
    let [SessionEventKind::ToolCallUpdated(u)] = &out[..] else { panic!("one update: {out:?}") };
    assert_eq!(u.id.0, "c1");
    assert_eq!(u.status, None);
    assert_eq!(u.content, Some(text("par")));
}

#[test]
fn row_tool_end_completes_with_the_result_text() {
    let mut s = st();
    let result = json!({"content": [{"type": "text", "text": "a.txt"}], "details": null, "isError": false});
    let out = run(
        &mut s,
        &json!({"type": "tool_execution_end", "toolCallId": "c1", "isError": false, "result": result}),
    );
    let [SessionEventKind::ToolCallUpdated(u)] = &out[..] else { panic!("one update: {out:?}") };
    assert_eq!(u.status, Some(ToolCallStatus::Completed));
    assert_eq!(u.content, Some(text("a.txt")));
}

#[test]
fn row_tool_end_with_is_error_fails() {
    let mut s = st();
    let result = json!({"content": [{"type": "text", "text": "boom"}]});
    let out = run(
        &mut s,
        &json!({"type": "tool_execution_end", "toolCallId": "c1", "isError": true, "result": result}),
    );
    let [SessionEventKind::ToolCallUpdated(u)] = &out[..] else { panic!("one update") };
    assert_eq!(u.status, Some(ToolCallStatus::Failed));
    assert_eq!(u.content, Some(text("boom")));
}

#[test]
fn row_tool_end_without_result_text_sets_no_content() {
    let mut s = st();
    let out = run(&mut s, &json!({"type": "tool_execution_end", "toolCallId": "c1", "isError": false}));
    let [SessionEventKind::ToolCallUpdated(u)] = &out[..] else { panic!("one update") };
    assert_eq!(u.content, None);
}

#[test]
fn row_tool_result_messages_emit_nothing_live() {
    let mut s = st();
    let m = json!({"role": "toolResult", "toolCallId": "c1", "toolName": "bash", "isError": false,
                   "content": [{"type": "text", "text": "a.txt"}], "timestamp": 9});
    assert!(run(&mut s, &json!({"type": "message_start", "message": m})).is_empty());
    assert!(run(&mut s, &json!({"type": "message_end", "message": m})).is_empty());
}

fn bash(s: &mut dirigent_prime::map::MapState, end: &serde_json::Value) -> Vec<SessionEventKind> {
    let mut out = run(s, &json!({"type": "bash_start", "runId": "r1", "command": "make"}));
    out.extend(run(s, &json!({"type": "bash_output", "chunk": "line 1\n"})));
    out.extend(run(s, end));
    out
}

#[test]
fn row_bash_run_maps_to_start_output_and_status() {
    let mut s = st();
    let out = bash(&mut s, &json!({"type": "bash_end", "runId": "r1", "exitCode": 0}));
    assert_eq!(out.len(), 3);
    let SessionEventKind::ItemAdded(TranscriptItem::ToolCall(call)) = &out[0] else { panic!("item first") };
    assert_eq!((call.id.0.as_str(), call.title.as_str(), call.kind), ("bash:r1", "make", ToolKind::Execute));
    let SessionEventKind::ToolCallUpdated(o) = &out[1] else { panic!("output") };
    assert_eq!(o.content, Some(text("line 1\n")));
    let SessionEventKind::ToolCallUpdated(e) = &out[2] else { panic!("status") };
    assert_eq!(e.status, Some(ToolCallStatus::Completed));
}

#[test]
fn row_bash_nonzero_exit_or_cancel_fails() {
    let mut s = st();
    let out = bash(&mut s, &json!({"type": "bash_end", "runId": "r1", "exitCode": 2}));
    assert!(
        matches!(&out[2], SessionEventKind::ToolCallUpdated(u) if u.status == Some(ToolCallStatus::Failed))
    );
    let out = bash(&mut s, &json!({"type": "bash_end", "runId": "r1", "cancelled": true}));
    assert!(
        matches!(&out[2], SessionEventKind::ToolCallUpdated(u) if u.status == Some(ToolCallStatus::Failed))
    );
}

#[test]
fn row_bash_output_keeps_only_the_last_64_kib() {
    let mut s = st();
    run(&mut s, &json!({"type": "bash_start", "runId": "r1", "command": "yes"}));
    run(&mut s, &json!({"type": "bash_output", "chunk": "a".repeat(70_000)}));
    let out = run(&mut s, &json!({"type": "bash_output", "chunk": "TAIL"}));
    let SessionEventKind::ToolCallUpdated(u) = &out[0] else { panic!("update") };
    let Some(content) = &u.content else { panic!("content") };
    let ToolContent::Text { text } = &content[0] else { panic!("text") };
    assert_eq!(text.len(), 64 * 1024);
    assert!(text.ends_with("TAIL"));
}

#[test]
fn row_bash_output_and_end_without_a_start_are_ignored() {
    let mut s = st();
    assert!(run(&mut s, &json!({"type": "bash_output", "chunk": "x"})).is_empty());
    assert!(run(&mut s, &json!({"type": "bash_end", "runId": "zz", "exitCode": 0})).is_empty());
    let _ = asst(&json!([]), 0);
}
