//! Tests 3, 4, 5 and 7: `map_stored_transcript` against Hermes' own projection rows, every row kind of the
//! reference table, damaged rows, and the equality with the local `state.db` reader.

use dirigent_hermes::history::map_stored_transcript;
use dirigent_types::{
    CompactionStatus, NoticeLevel, PlanEntryStatus, ToolCallStatus, ToolContent, ToolKind, TranscriptItem,
};
use serde_json::json;

use super::common::{self, expected_json, listing, normal};
use super::{items_of, local, row};

fn texts(id: &str) -> Vec<String> {
    items_of(id)
        .into_iter()
        .filter_map(|item| match item {
            TranscriptItem::UserMessage { text, .. } | TranscriptItem::AgentMessage { text, .. } => {
                Some(text)
            }
            _ => None,
        })
        .collect()
}

/// 3: the projection's own facts, read from Hermes' rows without the mapper: order, compacted rows kept, model-only
/// and hidden rows skipped, one copy of a tool call, compression ancestors first.
#[test]
fn transcripts_keep_hermes_order_and_skips() {
    let skipped = ["failed_turn", "steer", "process_complete", "internal_notification", "hidden"];
    for entry in listing() {
        let id = entry["session_id"].as_str().unwrap();
        let oracle: Vec<String> = expected_json(id)
            .iter()
            .filter(|r| {
                r["row_kind"] == "message" && matches!(r["role"].as_str(), Some("user" | "assistant"))
            })
            .filter(|r| !r["display_kind"].as_str().is_some_and(|kind| skipped.contains(&kind)))
            .map(|r| r["text"].as_str().unwrap_or_default().trim().to_owned())
            .filter(|text| !text.is_empty())
            .collect();
        assert_eq!(texts(id), oracle, "{id}");
    }
    // Compression ancestors first: the child's transcript starts with the parent's two rows.
    assert_eq!(
        texts("20260101_040100_aaaa06"),
        ["Parent question", "Parent answer", "Child question", "Child answer"]
    );
    let odd = texts("20260101_020000_aaaa03").join("|");
    assert!(!odd.contains("merged for the model only") && !odd.contains("hidden scaffolding"), "{odd}");
    let compacted = texts("20260101_030000_aaaa04");
    assert_eq!(compacted.iter().filter(|t| *t == "Now the tests").count(), 1, "{compacted:?}");
    assert_eq!(compacted[0], "Start the migration");
    let calls: Vec<_> = items_of("20260101_000000_aaaa01")
        .into_iter()
        .filter_map(
            |item| if let TranscriptItem::ToolCall(call) = item { Some(call.id.to_string()) } else { None },
        )
        .collect();
    assert_eq!(calls, ["call-1", "call-2"]);
}

/// 4 on the fixtures: the todo session yields a `Plan`, the refused row the warning, the compacted session a
/// `Compaction` between the archived rows and the live ones.
#[test]
fn the_projection_of_hermes_yields_plan_refusal_and_compaction() {
    let todo = items_of("20260101_010000_aaaa02");
    assert!(
        todo.iter().any(|i| matches!(i, TranscriptItem::Plan { entries } if entries.len() == 2)),
        "{todo:?}"
    );
    assert!(!todo.iter().any(|i| matches!(i, TranscriptItem::ToolCall(_))));
    let odd = items_of("20260101_020000_aaaa03");
    assert!(odd.iter().any(|i| matches!(i, TranscriptItem::Notice { level: NoticeLevel::Warning, .. })));
    assert!(odd.iter().any(
        |i| matches!(i, TranscriptItem::Notice { level: NoticeLevel::Error, text } if text.contains("provider error"))
    ));
    let compacted = items_of("20260101_030000_aaaa04");
    let at =
        compacted.iter().position(|i| matches!(i, TranscriptItem::Compaction(_))).expect("a compaction item");
    let TranscriptItem::Compaction(c) = &compacted[at] else { unreachable!() };
    assert!(c.summary.as_deref().is_some_and(|s| s.contains("Migrate the build")));
    assert!(
        matches!(&compacted[at - 1], TranscriptItem::AgentMessage { text, .. } if text == "Running them.")
    );
    let plain = items_of("20260101_000000_aaaa01");
    assert!(
        plain
            .iter()
            .any(|i| matches!(i, TranscriptItem::UserMessage { text, .. } if text.contains("[image]")))
    );
}

fn notice(item: Option<TranscriptItem>) -> (NoticeLevel, String) {
    match item {
        Some(TranscriptItem::Notice { level, text }) => (level, text),
        other => panic!("notice, got {other:?}"),
    }
}

/// 4: every row kind maps as the table of the reference (section 4.1) says.
#[test]
fn every_row_kind_maps_as_the_reference_table() {
    let message = |extra: serde_json::Value| {
        let mut base = json!({"row_kind": "message"});
        base.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        row(base)
    };
    let todos = json!([{"content": "a", "status": "completed"}, {"content": "b", "status": "cancelled"},
                       {"content": "c", "status": "in_progress"}, {"content": "d"}]);
    let rows = vec![
        message(json!({"role": "user", "text": "hi", "row_id": 1})),
        message(json!({"role": "user", "text": "no", "row_id": 2, "display_kind": "content_refused"})),
        message(
            json!({"role": "assistant", "text": "answer", "row_id": 3, "reasoning": "old", "reasoning_content": "new"}),
        ),
        message(json!({"role": "assistant", "text": "plain", "row_id": 4, "reasoning": "kept"})),
        message(json!({"role": "tool", "name": "terminal", "tool_call_id": "c1", "args": {"command": "ls"}})),
        message(
            json!({"role": "tool", "name": "patch", "tool_call_id": "c2", "content": "{\"success\": true}",
                       "args": {"path": "a", "old_string": "x", "new_string": "y"}}),
        ),
        message(json!({"role": "tool", "name": "patch", "tool_call_id": "c3", "args": {"path": "a"},
                       "content": "{\"success\": false, \"error\": \"no\"}"})),
        message(json!({"role": "tool", "name": "todo", "tool_call_id": "c4", "args": {"todos": todos}})),
        message(json!({"role": "assistant", "text": "boom", "row_id": 5, "display_kind": "failed_turn"})),
        message(json!({"role": "user", "text": "steered", "row_id": 6, "display_kind": "steer"})),
        message(json!({"role": "user", "text": "done", "row_id": 7, "display_kind": "process_complete"})),
        message(
            json!({"role": "user", "text": "bg", "row_id": 8, "display_kind": "async_delegation_complete"}),
        ),
        message(json!({"role": "user", "text": "x", "row_id": 9, "display_kind": "hidden"})),
        message(json!({"role": "user", "text": "x", "row_id": 10, "display_kind": "internal_notification"})),
        row(json!({"role": "system", "row_kind": "compaction", "text": "the summary", "row_id": 11,
                   "compacted_messages": 4})),
    ];
    let out = map_stored_transcript(&rows);
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    let mut items = out.items.into_iter();
    assert!(
        matches!(items.next(), Some(TranscriptItem::UserMessage { id, text, .. }) if id.to_string() == "hermes:1" && text == "hi")
    );
    assert!(matches!(items.next(), Some(TranscriptItem::UserMessage { .. })));
    assert!(
        matches!(items.next(), Some(TranscriptItem::Notice { level: NoticeLevel::Warning, text }) if text.contains("refused"))
    );
    // `reasoning_content` wins over `reasoning`, and the thought comes before the message.
    assert!(matches!(items.next(), Some(TranscriptItem::Thought { text, .. }) if text == "new"));
    assert!(matches!(items.next(), Some(TranscriptItem::AgentMessage { text, .. }) if text == "answer"));
    assert!(matches!(items.next(), Some(TranscriptItem::Thought { text, .. }) if text == "kept"));
    assert!(matches!(items.next(), Some(TranscriptItem::AgentMessage { text, .. }) if text == "plain"));
    let Some(TranscriptItem::ToolCall(call)) = items.next() else { panic!("tool call") };
    assert_eq!(
        (call.id.to_string().as_str(), call.title.as_str(), call.kind),
        ("c1", "terminal", ToolKind::Execute)
    );
    assert_eq!(call.status, ToolCallStatus::Completed);
    assert_eq!(call.raw_input, Some(json!({"command": "ls"})));
    let Some(TranscriptItem::ToolCall(patch)) = items.next() else { panic!("patch") };
    assert_eq!((patch.kind, patch.status), (ToolKind::Edit, ToolCallStatus::Completed));
    assert!(matches!(patch.content.as_slice(), [ToolContent::Diff { new_text, .. }] if new_text == "y"));
    let Some(TranscriptItem::ToolCall(failed)) = items.next() else { panic!("failed") };
    assert_eq!(failed.status, ToolCallStatus::Failed);
    assert!(matches!(failed.content.as_slice(), [ToolContent::Text { text }] if text.contains("\"error\"")));
    let Some(TranscriptItem::Plan { entries }) = items.next() else { panic!("a todo row is a plan") };
    let statuses: Vec<_> = entries.iter().map(|e| e.status).collect();
    assert_eq!(
        statuses,
        [
            PlanEntryStatus::Completed,
            PlanEntryStatus::Completed,
            PlanEntryStatus::InProgress,
            PlanEntryStatus::Pending
        ]
    );
    assert_eq!(notice(items.next()), (NoticeLevel::Error, "boom".to_owned()));
    assert_eq!(notice(items.next()), (NoticeLevel::Info, "steered".to_owned()));
    assert_eq!(notice(items.next()), (NoticeLevel::Info, "done".to_owned()));
    assert_eq!(notice(items.next()), (NoticeLevel::Info, "bg".to_owned()));
    let Some(TranscriptItem::Compaction(compaction)) = items.next() else { panic!("compaction") };
    assert_eq!(
        (compaction.status, compaction.summary.as_deref()),
        (CompactionStatus::Completed, Some("the summary"))
    );
    assert!(items.next().is_none(), "hidden and internal rows are skipped");
}

/// 5 (remote half): rows of an unknown kind or role, and a todo row without a list, give warnings, never a panic.
#[test]
fn damaged_rows_give_warnings_not_panics() {
    let rows = vec![
        row(json!({"role": "user", "row_kind": "message", "text": "ok", "row_id": 1})),
        row(json!({"role": "alien", "row_kind": "message", "text": "?", "row_id": 2})),
        row(json!({"role": "user", "row_kind": "future-kind", "text": "?", "row_id": 3})),
        row(json!({"role": "tool", "row_kind": "message", "name": "todo", "args": "not an object"})),
        row(json!({"role": "tool", "row_kind": "message", "args": 5, "content": {"odd": true}})),
        row(json!({})),
        row(json!({"unknown": "everything", "role": "assistant", "text": "late", "row_id": 7})),
    ];
    let out = map_stored_transcript(&rows);
    // An unknown role, an unknown kind, a todo row without a list and a row with no role at all.
    assert_eq!(out.warnings.len(), 4, "{:?}", out.warnings);
    assert!(
        out.items.iter().any(|i| matches!(i, TranscriptItem::AgentMessage { text, .. } if text == "late"))
    );
    assert!(out.items.iter().any(|i| matches!(i, TranscriptItem::UserMessage { text, .. } if text == "ok")));
}

/// 7: on the gateway fixtures the remote mapping equals the local mapping of the same conversation.
#[test]
fn remote_mapping_equals_the_local_mapping() {
    let home = common::home_copy();
    // Sessions that the local reader (active rows of one session) and the gateway (display projection) show alike.
    for suffix in ["aaaa01", "aaaa02", "aaaa03", "aaaa05", "aaaa07", "aaaa08", "aaaa09", "aaaa10", "aaaa11"] {
        let id = listing()
            .iter()
            .map(|e| e["session_id"].as_str().unwrap().to_owned())
            .find(|id| id.ends_with(suffix))
            .unwrap();
        let local = normal(&local::load(home.path(), &id).transcript.items);
        assert_eq!(local, normal(&items_of(&id)), "{id}");
    }
}
