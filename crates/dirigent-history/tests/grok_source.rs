//! Acceptance tests for the Grok source (docs/plans/P1-history-parsers.md, task H8) against the synthetic fixtures in
//! `tests/fixtures/grok/sessions`.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};

use dirigent_history::sources::grok::{AGENT_ID, GrokSource};
use dirigent_history::timestamp::parse_rfc3339_ms;
use dirigent_history::{HistorySource, SessionKey, SourceEnv, SourceLocation, SourceRegistry, TokenUsage};
use dirigent_types::{
    AgentId, MessageId, StopReason, ToolCall, ToolCallId, ToolCallStatus, ToolContent, ToolKind,
    ToolLocation, TranscriptItem,
};

const DEMO: &str = "%2Fhome%2Fdev%2Fdemo";
const MAIN: &str = "0b9a1c2e-5555-4a5b-8c9d-000000000005";
const SUB: &str = "0b9a1c2e-6666-4a5b-8c9d-000000000006";
const NO_SUMMARY: &str = "0b9a1c2e-7777-4a5b-8c9d-000000000007";
const EMPTY: &str = "0b9a1c2e-8888-4a5b-8c9d-000000000008";
const OTHER: &str = "%2Fhome%2Fdev%2Fother";

fn sessions() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/grok/sessions")
}

fn source() -> GrokSource {
    GrokSource::with_sessions_dir(sessions())
}

fn updates_of(group: &str, id: &str) -> PathBuf {
    sessions().join(group).join(id).join("updates.jsonl")
}

fn ms(text: &str) -> i64 {
    parse_rfc3339_ms(text).unwrap()
}

fn entry_for(path: &Path) -> dirigent_history::ScanEntry {
    source().scan().unwrap().into_iter().find(|entry| entry.location.path == path).unwrap()
}

fn tool(id: &str, title: &str, kind: ToolKind, status: ToolCallStatus) -> ToolCall {
    ToolCall {
        id: ToolCallId::new(id),
        title: title.to_owned(),
        kind,
        status,
        content: Vec::new(),
        locations: Vec::new(),
        raw_input: None,
    }
}

#[test]
fn grok_1_scan_lists_session_transcripts_only() {
    let entries = source().scan().unwrap();
    let found: Vec<PathBuf> = entries.iter().map(|entry| entry.location.path.clone()).collect();
    let expected = vec![
        updates_of(DEMO, EMPTY),
        updates_of(DEMO, MAIN),
        updates_of(DEMO, SUB),
        updates_of(OTHER, NO_SUMMARY),
    ];
    let mut expected_sorted = expected;
    expected_sorted.sort();
    assert_eq!(found, expected_sorted, "summary.json and other files are not sessions");
    for entry in &entries {
        let session_dir = entry.location.path.parent().unwrap();
        let updates_len = std::fs::metadata(session_dir.join("updates.jsonl")).unwrap().len();
        let summary_len = std::fs::metadata(session_dir.join("summary.json")).map_or(0, |m| m.len());
        assert_eq!(entry.stamp.len, updates_len + summary_len, "stamp covers both files");
        assert!(entry.location.entry.is_none());
    }
}

#[test]
fn grok_1_missing_store_is_empty_not_an_error() {
    let missing = GrokSource::with_sessions_dir("/definitely/not/here/sessions");
    assert_eq!(missing.scan().unwrap(), Vec::new());
}

#[test]
fn grok_2_summary_of_the_main_session() {
    let meta = source().read_meta(&entry_for(&updates_of(DEMO, MAIN))).unwrap().unwrap();
    assert_eq!(meta.key, SessionKey::new(AGENT_ID, MAIN));
    assert_eq!(meta.title.as_deref(), Some("Fix README typo"), "generated_title wins");
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/demo"));
    assert_eq!(meta.git_branch.as_deref(), Some("main"));
    assert_eq!(meta.models, ["grok-4.5"]);
    assert_eq!(meta.created_at_ms, ms("2026-04-02T09:00:00Z"));
    assert_eq!(meta.updated_at_ms, ms("2026-04-02T09:00:08Z"));
    // One user prompt and two agent messages; thoughts and tool calls are not messages.
    assert_eq!(meta.message_count, 3);
    assert_eq!(meta.usage, TokenUsage::default());
    assert_eq!(meta.parent, None);
    assert!(meta.location.entry.is_none());
}

#[test]
fn grok_3_load_builds_the_expected_transcript() {
    let loaded = source().load(&SourceLocation::file(updates_of(DEMO, MAIN))).unwrap();
    assert_eq!(loaded.skipped_lines, 0);
    let items = loaded.transcript.items;
    let expected = vec![
        TranscriptItem::UserMessage {
            id: MessageId::new("grok-0"),
            text: "Please fix the typo in README.md".into(),
            attachments: Vec::new(),
        },
        // The completed update replaces the cumulative output and sets the status.
        TranscriptItem::ToolCall(ToolCall {
            locations: vec![ToolLocation { path: "/home/dev/demo/README.md".into(), line: None }],
            raw_input: Some(serde_json::json!({"target_file": "/home/dev/demo/README.md"})),
            content: vec![ToolContent::Text { text: "# Demo\n\nTeh quick brown fox.".into() }],
            ..tool("call-1", "Read README.md", ToolKind::Read, ToolCallStatus::Completed)
        }),
        // Thought fragments join directly.
        TranscriptItem::Thought { id: MessageId::new("grok-3"), text: "The README has a typo in it.".into() },
        // Two message chunks join into one item.
        TranscriptItem::AgentMessage {
            id: MessageId::new("grok-5"),
            text: "I found the typo and will fix it.".into(),
        },
        TranscriptItem::ToolCall(ToolCall {
            locations: vec![ToolLocation { path: "/home/dev/demo/README.md".into(), line: None }],
            raw_input: Some(serde_json::json!({
                "target_file": "/home/dev/demo/README.md",
                "old_string": "Teh",
                "new_string": "The"
            })),
            content: vec![ToolContent::Text { text: "Edited".into() }],
            ..tool("call-2", "Edit README.md", ToolKind::Edit, ToolCallStatus::Completed)
        }),
        // A message after a tool call is a new item.
        TranscriptItem::AgentMessage {
            id: MessageId::new("grok-10"),
            text: "Fixed: 'Teh' is now 'The'.".into(),
        },
        TranscriptItem::TurnEnded { stop_reason: StopReason::EndTurn },
    ];
    assert_eq!(items, expected);
}

#[test]
fn grok_4_tolerates_bad_and_truncated_lines() {
    let loaded = source().load(&SourceLocation::file(updates_of(OTHER, NO_SUMMARY))).unwrap();
    // "not json at all" and the truncated last line are counted; records of unknown kinds are not.
    assert_eq!(loaded.skipped_lines, 2);
    assert_eq!(
        loaded.transcript.items,
        vec![
            TranscriptItem::UserMessage {
                id: MessageId::new("grok-0"),
                text: "Check the build\nand report".into(),
                attachments: Vec::new()
            },
            // A non-text chunk is ignored; the next text starts a new message.
            TranscriptItem::AgentMessage { id: MessageId::new("grok-4"), text: "Build passes.".into() },
        ]
    );
}

#[test]
fn grok_5_every_byte_prefix_loads_without_panicking() {
    let full = std::fs::read(updates_of(DEMO, MAIN)).unwrap();
    let summary = std::fs::read(sessions().join(DEMO).join(MAIN).join("summary.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("%2Fhome%2Fdev%2Fdemo").join(MAIN);
    std::fs::create_dir_all(&session).unwrap();
    std::fs::write(session.join("summary.json"), &summary).unwrap();
    let file = session.join("updates.jsonl");
    let source = GrokSource::with_sessions_dir(dir.path());
    for end in 0..=full.len() {
        std::fs::write(&file, &full[..end]).unwrap();
        let location = SourceLocation::file(&file);
        let _ = source.load(&location).unwrap();
        let entry = dirigent_history::ScanEntry { location, stamp: dirigent_history::SourceStamp::default() };
        let _ = source.read_meta(&entry);
    }
}

#[test]
fn grok_6_home_default_and_relocation() {
    let env = SourceEnv::new(Some(PathBuf::from("/home/dev")));
    assert_eq!(GrokSource::new(&env).sessions_dir(), Some(Path::new("/home/dev/.grok/sessions")));
    let env = env.with_var("GROK_HOME", "/relocated/grok");
    assert_eq!(GrokSource::new(&env).sessions_dir(), Some(Path::new("/relocated/grok/sessions")));
    let env = env.with_var("GROK_HOME", "");
    assert_eq!(GrokSource::new(&env).sessions_dir(), Some(Path::new("/home/dev/.grok/sessions")));
}

#[test]
fn grok_7_read_meta_and_load_agree() {
    for id in [MAIN, SUB] {
        let location = SourceLocation::file(updates_of(DEMO, id));
        let entry = entry_for(&updates_of(DEMO, id));
        let meta = source().read_meta(&entry).unwrap().unwrap();
        assert_eq!(meta, source().load(&location).unwrap().meta, "{id}");
    }
}

#[test]
fn grok_8_registry_finds_the_source_through_grok_home() {
    let env = SourceEnv::new(None).with_var("GROK_HOME", sessions().parent().unwrap().display().to_string());
    let registry = SourceRegistry::with_builtin_sources(&env);
    let agent = AgentId::new(AGENT_ID);
    assert!(registry.get(&agent).is_some(), "grok is registered");
    let loaded = registry.load(&agent, &SourceLocation::file(updates_of(DEMO, MAIN))).unwrap();
    assert_eq!(loaded.meta.title.as_deref(), Some("Fix README typo"));
}

#[test]
fn grok_9_chunks_join_and_tool_updates_merge_into_their_call() {
    let items = source().load(&SourceLocation::file(updates_of(DEMO, MAIN))).unwrap().transcript.items;
    let thoughts = items.iter().filter(|item| matches!(item, TranscriptItem::Thought { .. })).count();
    let messages = items.iter().filter(|item| matches!(item, TranscriptItem::AgentMessage { .. })).count();
    let calls = items.iter().filter(|item| matches!(item, TranscriptItem::ToolCall(_))).count();
    assert_eq!((thoughts, messages, calls), (1, 2, 2), "chunks join; updates do not create new calls");
}

#[test]
fn grok_10_a_cumulative_update_replaces_the_output_and_status() {
    let items = source().load(&SourceLocation::file(updates_of(DEMO, MAIN))).unwrap().transcript.items;
    let edit = items
        .iter()
        .find_map(|item| match item {
            TranscriptItem::ToolCall(call) if call.id == ToolCallId::new("call-2") => Some(call),
            _ => None,
        })
        .unwrap();
    assert_eq!(edit.status, ToolCallStatus::Completed);
    assert_eq!(edit.content, vec![ToolContent::Text { text: "Edited".into() }]);
}

#[test]
fn grok_11_a_subagent_names_its_parent() {
    let meta = source().read_meta(&entry_for(&updates_of(DEMO, SUB))).unwrap().unwrap();
    assert_eq!(meta.parent, Some(SessionKey::new(AGENT_ID, MAIN)));
    assert_eq!(meta.models, ["grok-4.5"], "the same model from the prompt and summary is listed once");
}

#[test]
fn grok_12_cwd_falls_back_to_the_decoded_group_name() {
    let meta = source().read_meta(&entry_for(&updates_of(OTHER, NO_SUMMARY))).unwrap().unwrap();
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/other"));
    assert_eq!(meta.title.as_deref(), Some("Check the build"), "title from the first prompt line");
}

#[test]
fn grok_13_session_without_content_is_not_listed() {
    let entry = entry_for(&updates_of(DEMO, EMPTY));
    assert_eq!(source().read_meta(&entry).unwrap(), None);
}

#[test]
fn grok_14_locate_maps_both_session_files_to_the_transcript() {
    let src = source();
    let expected = SourceLocation::file(updates_of(DEMO, MAIN));
    assert_eq!(src.locate(&sessions().join(DEMO).join(MAIN).join("summary.json")), Some(expected.clone()));
    assert_eq!(src.locate(&sessions().join(DEMO).join(MAIN).join("updates.jsonl")), Some(expected));
    assert_eq!(src.locate(&sessions().join(DEMO).join(MAIN).join("chat_history.jsonl")), None);
}
