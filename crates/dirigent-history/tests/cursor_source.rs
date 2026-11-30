//! Acceptance tests for the Cursor source (docs/plans/P1-history-parsers-db.md, H17). Every store is built at test
//! time in a temporary directory by `support::cursor_db`; nothing here reads a real Cursor store.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::{Path, PathBuf};

use dirigent_history::sources::cursor::{AGENT_ID, CursorSource};
use dirigent_history::{HistorySource, SourceEnv, SourceLocation, SourceRegistry};
use dirigent_types::{
    AgentId, MessageId, ToolCall, ToolCallId, ToolCallStatus, ToolContent, ToolKind, TranscriptItem,
};
use serde_json::json;
use support::cursor_db::{blob_id, chat_json, root_state, turn_blobs, write_store};
use support::ms;

/// A fixture config directory with one chat (a user prompt, a thought, a shell call and an answer).
fn chat_fixture(dir: &Path) -> PathBuf {
    let (turn, blobs) = turn_blobs(0);
    let root_id = blob_id(100);
    let mut all = blobs;
    all.push((root_id.clone(), root_state(&[turn])));
    let store = dir.join("chats").join("0f1e2d3c").join("chat-1").join("store.db");
    write_store(&store, &chat_json(None, &root_id, false), &all);
    store
}

/// An ACP session with a `meta.json` sidecar giving the cwd and title, and no repository in the state.
fn acp_fixture(dir: &Path) -> PathBuf {
    let (turn, blobs) = turn_blobs(0);
    let root_id = blob_id(100);
    let mut all = blobs;
    let mut root = Vec::new();
    support::cursor_db::put_bytes(&mut root, 8, &turn);
    all.push((root_id.clone(), root));
    let session = dir.join("acp-sessions").join("acp-1");
    std::fs::create_dir_all(&session).unwrap();
    std::fs::write(
        session.join("meta.json"),
        r#"{"schemaVersion":1,"cwd":"/home/dev/acp","title":"ACP title"}"#,
    )
    .unwrap();
    let store = session.join("store.db");
    write_store(&store, &chat_json(None, &root_id, false), &all);
    store
}

fn source(dir: &Path) -> CursorSource {
    CursorSource::with_config_dir(dir)
}

fn expected_items() -> Vec<TranscriptItem> {
    vec![
        TranscriptItem::UserMessage {
            id: MessageId::new("cursor-turn-0-user"),
            text: "Fix the parser".to_owned(),
            attachments: Vec::new(),
        },
        TranscriptItem::Thought {
            id: MessageId::new("cursor-turn-0-step-0-thought"),
            text: "Check the store first".to_owned(),
        },
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("call-1"),
            title: "ls -la".to_owned(),
            kind: ToolKind::Execute,
            status: ToolCallStatus::Completed,
            content: vec![ToolContent::Text { text: "total 0".to_owned() }],
            locations: Vec::new(),
            raw_input: Some(json!({ "command": "ls -la" })),
        }),
        TranscriptItem::AgentMessage {
            id: MessageId::new("cursor-turn-0-step-2-text"),
            text: "All done.".to_owned(),
        },
    ]
}

/// C1: scan lists exactly the stores, with stamps that match the files; a missing store is empty.
#[test]
fn cursor_c1_scan_lists_exactly_the_stores() {
    let dir = tempfile::tempdir().unwrap();
    let store = chat_fixture(dir.path());
    let entries = source(dir.path()).scan().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].location, SourceLocation::file(&store));
    assert!(entries[0].stamp.len > 0);

    let missing = tempfile::tempdir().unwrap();
    assert!(
        source(&missing.path().join("absent")).scan().unwrap().is_empty(),
        "a missing store lists nothing"
    );
}

/// C2: `read_meta` of the chat asserts every summary field.
#[test]
fn cursor_c2_read_meta_fields() {
    let dir = tempfile::tempdir().unwrap();
    let store = chat_fixture(dir.path());
    let src = source(dir.path());
    let entry = src.scan().unwrap().remove(0);
    let meta = src.read_meta(&entry).unwrap().expect("the chat has a turn");
    assert_eq!(meta.key.native_id, "chat-1");
    assert_eq!(meta.title.as_deref(), Some("Fix the parser"));
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/demo"));
    assert_eq!(meta.git_branch.as_deref(), Some("main"));
    assert_eq!(meta.models, vec!["claude-sonnet-4.5".to_owned()]);
    assert_eq!(meta.created_at_ms, ms("2026-01-01T00:00:00Z"));
    assert!(meta.updated_at_ms >= meta.created_at_ms);
    assert_eq!(meta.message_count, 2);
    assert_eq!(meta.parent, None);
    assert_eq!(meta.location, SourceLocation::file(&store));
    assert_eq!(meta.stamp, entry.stamp);
}

/// C3: load of the chat equals the expected transcript exactly.
#[test]
fn cursor_c3_load_equals_expected_items() {
    let dir = tempfile::tempdir().unwrap();
    let store = chat_fixture(dir.path());
    let loaded = source(dir.path()).load(&SourceLocation::file(&store)).unwrap();
    assert_eq!(loaded.transcript.items, expected_items());
    assert_eq!(loaded.skipped_lines, 0);
}

/// C6: the directory resolves from the home default, `CURSOR_CONFIG_DIR` and `XDG_CONFIG_HOME`.
#[test]
fn cursor_c6_config_dir_resolution() {
    let home = PathBuf::from("/home/dev");
    let default = CursorSource::new(&SourceEnv::new(Some(home.clone())));
    assert_eq!(default.watch_roots(), vec![home.join(".cursor/chats"), home.join(".cursor/acp-sessions")]);

    let relocated =
        CursorSource::new(&SourceEnv::new(Some(home.clone())).with_var("CURSOR_CONFIG_DIR", "/opt/cur"));
    assert_eq!(
        relocated.watch_roots(),
        vec![PathBuf::from("/opt/cur/chats"), PathBuf::from("/opt/cur/acp-sessions")]
    );

    let xdg = CursorSource::new(&SourceEnv::new(Some(home)).with_var("XDG_CONFIG_HOME", "/xdg"));
    assert_eq!(
        xdg.watch_roots(),
        vec![PathBuf::from("/xdg/cursor/chats"), PathBuf::from("/xdg/cursor/acp-sessions")]
    );
}

/// C7: `read_meta` and `load` agree on the summary.
#[test]
fn cursor_c7_read_meta_and_load_agree() {
    let dir = tempfile::tempdir().unwrap();
    chat_fixture(dir.path());
    let src = source(dir.path());
    let entry = src.scan().unwrap().remove(0);
    let meta = src.read_meta(&entry).unwrap().unwrap();
    let loaded = src.load(&entry.location).unwrap();
    assert_eq!(meta, loaded.meta);
}

/// C8: the registry built from the built-in sources finds the store through `CURSOR_CONFIG_DIR`.
#[test]
fn cursor_c8_registry_finds_the_store_through_the_relocation_variable() {
    let dir = tempfile::tempdir().unwrap();
    chat_fixture(dir.path());
    let env = SourceEnv::new(None).with_var("CURSOR_CONFIG_DIR", dir.path());
    let registry = SourceRegistry::with_builtin_sources(&env);
    let src = registry.get(&AgentId::new(AGENT_ID)).expect("cursor is registered");
    assert_eq!(src.scan().unwrap().len(), 1);
}

/// Task 9: the ACP session's cwd and title come from its meta.json.
#[test]
fn cursor_9_acp_session_cwd_from_meta_json() {
    let dir = tempfile::tempdir().unwrap();
    let store = acp_fixture(dir.path());
    let src = source(dir.path());
    let entry = src.scan().unwrap().remove(0);
    let meta = src.read_meta(&entry).unwrap().unwrap();
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/acp"));
    assert_eq!(meta.title.as_deref(), Some("ACP title"));
    assert_eq!(meta.location, SourceLocation::file(&store));
}

/// Task 10: a store whose root blob is missing is an empty session, not an error.
#[test]
fn cursor_10_missing_root_blob_is_an_empty_session() {
    let dir = tempfile::tempdir().unwrap();
    let (turn, blobs) = turn_blobs(0);
    let _ = turn;
    let store = dir.path().join("chats").join("aa").join("chat-2").join("store.db");
    write_store(&store, &chat_json(None, &blob_id(200), false), &blobs);
    let src = source(dir.path());
    let entry = src.scan().unwrap().remove(0);
    assert_eq!(src.read_meta(&entry).unwrap(), None);
    let loaded = src.load(&entry.location).unwrap();
    assert!(
        loaded.transcript.items.is_empty(),
        "a missing root blob loads no items, got {:?}",
        loaded.transcript.items
    );
}

/// Task 12: the model is the chat metadata's lastUsedModel.
#[test]
fn cursor_12_model_from_last_used_model() {
    let dir = tempfile::tempdir().unwrap();
    chat_fixture(dir.path());
    let src = source(dir.path());
    let entry = src.scan().unwrap().remove(0);
    let meta = src.read_meta(&entry).unwrap().unwrap();
    assert_eq!(meta.model(), Some("claude-sonnet-4.5"));
}
