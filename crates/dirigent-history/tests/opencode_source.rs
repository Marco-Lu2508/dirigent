// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Acceptance tests for the `OpenCode` source (docs/plans/P1-history-parsers-db.md, H15) against synthetic databases
//! that `tests/support/opencode_db.rs` builds in a temporary directory.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use dirigent_history::sources::opencode::{AGENT_ID, OpencodeSource};
use dirigent_history::{HistorySource, SourceEnv, SourceLocation};
use dirigent_types::{
    MessageId, NoticeLevel, ToolCall, ToolCallId, ToolCallStatus, ToolContent, ToolKind, ToolLocation,
    TranscriptItem,
};
use serde_json::json;
use support::opencode_db::{CHILD, EMPTY, ROOT, build};

fn env_for(dir: &std::path::Path) -> SourceEnv {
    SourceEnv::new(Some(dir.join("no-home")))
}

fn tool<'a>(items: &'a [TranscriptItem], id: &str) -> &'a dirigent_types::ToolCall {
    items
        .iter()
        .find_map(|item| match item {
            TranscriptItem::ToolCall(call) if call.id.as_str() == id => Some(call),
            _ => None,
        })
        .expect("tool call present")
}

#[test]
fn h15_c1_scan_lists_every_session_with_its_stamp() {
    let dir = tempfile::tempdir().unwrap();
    let db = build(dir.path(), true);
    let entries = OpencodeSource::with_db_path(&db).scan().unwrap();
    let ids: Vec<String> = entries.iter().map(|e| e.location.entry.clone().unwrap()).collect();
    // Newest session first (time_created DESC).
    assert_eq!(ids, vec![CHILD, ROOT, EMPTY]);
    let root = entries.iter().find(|e| e.location.entry.as_deref() == Some(ROOT)).unwrap();
    assert_eq!(root.stamp.len, 3, "message rows of the root session");
    assert_eq!(root.stamp.modified_ms, 9000);
}

#[test]
fn h15_c1_missing_store_scans_empty() {
    let dir = tempfile::tempdir().unwrap();
    let source = OpencodeSource::with_db_path(dir.path().join("absent.db"));
    let found = source.scan().unwrap();
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn h15_c2_read_meta_of_root_session() {
    let dir = tempfile::tempdir().unwrap();
    let db = build(dir.path(), true);
    let source = OpencodeSource::with_db_path(&db);
    let entry =
        source.scan().unwrap().into_iter().find(|e| e.location.entry.as_deref() == Some(ROOT)).unwrap();
    let meta = source.read_meta(&entry).unwrap().expect("root has messages");
    assert_eq!(meta.key.agent_id.as_str(), AGENT_ID);
    assert_eq!(meta.key.native_id, ROOT);
    assert_eq!(meta.title.as_deref(), Some("Fix the parser"), "first prompt when the session has no title");
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/demo"));
    assert_eq!(meta.git_branch, None);
    assert_eq!(meta.models, vec!["model-a".to_owned(), "model-b".to_owned()]);
    assert_eq!(meta.created_at_ms, 1000);
    assert_eq!(meta.updated_at_ms, 3000, "newest conversation record");
    assert_eq!(meta.message_count, 3, "one user message and two agent messages");
    assert_eq!(meta.usage.input_tokens, 150);
    assert_eq!(meta.usage.output_tokens, 37, "20 + 7 reasoning + 10");
    assert_eq!(meta.usage.cache_read_tokens, 10);
    assert_eq!(meta.usage.cache_write_tokens, 3);
    assert_eq!(meta.parent, None);
    assert_eq!(meta.location, SourceLocation::entry(&db, ROOT));
    assert_eq!(meta.stamp, entry.stamp);
}

#[test]
fn h15_c7_read_meta_and_load_agree() {
    let dir = tempfile::tempdir().unwrap();
    let db = build(dir.path(), true);
    let source = OpencodeSource::with_db_path(&db);
    for entry in source.scan().unwrap() {
        let loaded = source.load(&entry.location).unwrap();
        let meta = source.read_meta(&entry).unwrap();
        assert_eq!(meta.as_ref(), (loaded.meta.message_count > 0).then_some(&loaded.meta));
    }
}

#[test]
fn h15_c3_load_maps_root_session_to_the_transcript() {
    let dir = tempfile::tempdir().unwrap();
    let db = build(dir.path(), true);
    let loaded = OpencodeSource::with_db_path(&db).load(&SourceLocation::entry(&db, ROOT)).unwrap();
    let lib = "/home/dev/demo/src/lib.rs";
    let location = vec![ToolLocation { path: lib.to_owned(), line: None }];
    let call = |id: &str, title: &str, kind, status, content, input: serde_json::Value| {
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new(id),
            title: title.to_owned(),
            kind,
            status,
            content,
            locations: if input.get("filePath").is_some() { location.clone() } else { Vec::new() },
            raw_input: Some(input),
        })
    };
    let expected = vec![
        TranscriptItem::UserMessage {
            id: MessageId::new("m1"),
            text: "Fix the parser\n\n@src/main.rs".to_owned(),
            attachments: Vec::new(),
        },
        TranscriptItem::Thought { id: MessageId::new("m2#t1"), text: "Need to read the file.".to_owned() },
        TranscriptItem::AgentMessage { id: MessageId::new("m2#2"), text: "Reading it now.".to_owned() },
        call(
            "c1",
            "read src/lib.rs",
            ToolKind::Read,
            ToolCallStatus::Completed,
            vec![ToolContent::Text { text: "fn main() {}".to_owned() }],
            json!({"filePath": lib}),
        ),
        call(
            "c2",
            &format!("edit {lib}"),
            ToolKind::Edit,
            ToolCallStatus::Completed,
            vec![ToolContent::Diff {
                path: lib.to_owned(),
                old_text: Some("fn a() {}".to_owned()),
                new_text: "fn b() {}".to_owned(),
            }],
            json!({"filePath": lib, "oldString": "fn a() {}", "newString": "fn b() {}"}),
        ),
        call(
            "c3",
            "bash cargo test",
            ToolKind::Execute,
            ToolCallStatus::Failed,
            vec![ToolContent::Text { text: "exit 101".to_owned() }],
            json!({"command": "cargo test"}),
        ),
        TranscriptItem::Notice { level: NoticeLevel::Info, text: "Context compacted".to_owned() },
        TranscriptItem::AgentMessage {
            id: MessageId::new("m3#1"),
            text: "All fixed.\n\n@notes.md".to_owned(),
        },
    ];
    assert_eq!(loaded.transcript.items, expected);
    assert_eq!(loaded.skipped_lines, 0);
}

#[test]
fn h15_9_sub_agent_session_names_its_parent() {
    let dir = tempfile::tempdir().unwrap();
    let db = build(dir.path(), true);
    let source = OpencodeSource::with_db_path(&db);
    let meta = source.load(&SourceLocation::entry(&db, CHILD)).unwrap().meta;
    assert_eq!(meta.parent.map(|key| key.native_id), Some(ROOT.to_owned()));
    assert_eq!(meta.title.as_deref(), Some("Sub task"));
}

#[test]
fn h15_10_missing_part_table_still_scans_and_loads_without_tools() {
    let dir = tempfile::tempdir().unwrap();
    let db = build(dir.path(), false);
    let source = OpencodeSource::with_db_path(&db);
    assert_eq!(source.scan().unwrap().len(), 3);
    let loaded = source.load(&SourceLocation::entry(&db, ROOT)).unwrap();
    assert!(loaded.transcript.items.iter().all(|i| !matches!(i, TranscriptItem::ToolCall(_))));
    assert_eq!(loaded.skipped_lines, 0);
}

#[test]
fn h15_11_opencode_db_relative_absolute_and_memory() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("xdg");
    std::fs::create_dir_all(data.join("opencode")).unwrap();
    let relative = build(&data.join("opencode"), true);
    std::fs::rename(&relative, data.join("opencode").join("custom.db")).unwrap();

    let rel_env = env_for(dir.path()).with_var("XDG_DATA_HOME", &data).with_var("OPENCODE_DB", "custom.db");
    assert_eq!(
        OpencodeSource::new(&rel_env).db_path(),
        Some(data.join("opencode").join("custom.db").as_path())
    );
    assert_eq!(OpencodeSource::new(&rel_env).scan().unwrap().len(), 3);

    let abs = dir.path().join("elsewhere.db");
    std::fs::copy(data.join("opencode").join("custom.db"), &abs).unwrap();
    let abs_env = env_for(dir.path()).with_var("XDG_DATA_HOME", &data).with_var("OPENCODE_DB", &abs);
    assert_eq!(OpencodeSource::new(&abs_env).db_path(), Some(abs.as_path()));
    assert_eq!(OpencodeSource::new(&abs_env).scan().unwrap().len(), 3);

    let memory_env = env_for(dir.path()).with_var("OPENCODE_DB", ":memory:");
    assert_eq!(OpencodeSource::new(&memory_env).db_path(), None);
    let found = OpencodeSource::new(&memory_env).scan().unwrap();
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn h15_12_failed_tool_part_fails_its_call() {
    let dir = tempfile::tempdir().unwrap();
    let db = build(dir.path(), true);
    let loaded = OpencodeSource::with_db_path(&db).load(&SourceLocation::entry(&db, ROOT)).unwrap();
    let bash = tool(&loaded.transcript.items, "c3");
    assert_eq!(bash.status, ToolCallStatus::Failed);
    assert_eq!(bash.kind, ToolKind::Execute);
}

#[test]
fn h15_13_usage_sums_every_assistant_message() {
    let dir = tempfile::tempdir().unwrap();
    let db = build(dir.path(), true);
    let loaded = OpencodeSource::with_db_path(&db).load(&SourceLocation::entry(&db, ROOT)).unwrap();
    assert_eq!(loaded.meta.usage.input_tokens, 100 + 50, "m2 and m3");
    assert_eq!(loaded.meta.usage.output_tokens, 20 + 7 + 10, "reasoning tokens count as output");
}
