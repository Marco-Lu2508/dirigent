//! Acceptance tests of the `PrimeCortex` source on synthetic `primecortex.chat.db`
//! files built at test time. The real `PrimeCortex` data directory is never opened.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::path::{Path, PathBuf};

use dirigent_history::meta::{SessionKey, SourceLocation};
use dirigent_history::sources::primecortex::{AGENT_ID, PrimeCortexSource};
use dirigent_history::{HistorySource, LoadedSession};
use dirigent_types::{ToolCallId, ToolCallStatus, TranscriptItem};
use support::primecortex_db::{self as db, Session};

const MAIN: &str = "11111111-1111-4111-8111-111111111111";
const CHILD: &str = "22222222-2222-4222-8222-222222222222";
const EMPTY: &str = "33333333-3333-4333-8333-333333333333";

/// Builds `primecortex.chat.db` in a fresh temporary directory.
fn fixture() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("primecortex.chat.db");
    let conn = db::create(&path);

    let mut main = Session::new(MAIN, "/home/dev/demo");
    main.title = Some("Demo session");
    db::insert_session(&conn, &main);

    let mut child = Session::new(CHILD, "/home/dev/demo");
    child.parent_id = Some(MAIN);
    db::insert_session(&conn, &child);

    db::insert_session(&conn, &Session::new(EMPTY, "/home/dev/empty"));

    db::insert_message(&conn, MAIN, 1, r#"{"role":"system","content":[{"type":"text","text":"SYS"}]}"#);
    db::insert_message(
        &conn,
        MAIN,
        2,
        r#"{"role":"user","content":[{"type":"text","text":"Show the README"}]}"#,
    );
    db::insert_message(
        &conn,
        MAIN,
        3,
        r#"{"role":"assistant","content":[{"type":"thinking","text":"Need to read it."},{"type":"tool_call","id":"call_1","name":"fs.read","arguments":{"path":"/home/dev/demo/README.md"}}]}"#,
    );
    db::insert_message(
        &conn,
        MAIN,
        4,
        r#"{"role":"tool","content":[{"type":"tool_result","tool_call_id":"call_1","name":"fs.read","content":"Demo content","is_error":false}]}"#,
    );
    db::insert_message(
        &conn,
        MAIN,
        5,
        r#"{"role":"assistant","content":[{"type":"text","text":"The README says Demo."}]}"#,
    );
    db::insert_message(&conn, MAIN, 6, "not json at all");
    db::insert_message(&conn, CHILD, 1, r#"{"role":"user","content":[{"type":"text","text":"child task"}]}"#);
    drop(conn);
    (dir, path)
}

fn source(dir: &Path) -> PrimeCortexSource {
    PrimeCortexSource::with_data_dir(dir)
}

#[test]
fn scan_lists_nonempty_sessions_with_stamps() {
    let (dir, _) = fixture();
    let entries = source(dir.path()).scan().unwrap();
    let ids: Vec<&str> = entries.iter().filter_map(|e| e.location.entry.as_deref()).collect();
    assert!(ids.contains(&MAIN), "main listed: {ids:?}");
    assert!(ids.contains(&CHILD), "child listed: {ids:?}");
    assert!(!ids.contains(&EMPTY), "empty session not listed: {ids:?}");
    let main = entries.iter().find(|e| e.location.entry.as_deref() == Some(MAIN)).unwrap();
    assert_eq!(main.stamp.len, 6, "message count stamp");
    assert_eq!(main.stamp.modified_ms, 1_735_689_600_000, "seconds to milliseconds");
}

#[test]
fn scan_of_missing_database_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let entries = source(dir.path()).scan().unwrap();
    assert_eq!(entries, Vec::new());
}

#[test]
fn load_folds_transcript_and_meta() {
    let (dir, path) = fixture();
    let loaded: LoadedSession = source(dir.path()).load(&SourceLocation::entry(path, MAIN)).unwrap();
    assert_eq!(loaded.meta.key, SessionKey::new(AGENT_ID, MAIN));
    assert_eq!(loaded.meta.title.as_deref(), Some("Demo session"));
    assert_eq!(loaded.meta.cwd.as_deref(), Some("/home/dev/demo"));
    assert_eq!(loaded.meta.models, ["meta/muse-ember-1.1"]);
    assert_eq!(loaded.meta.created_at_ms, 1_735_689_600_000);
    assert_eq!(loaded.skipped_lines, 1, "the malformed payload is counted");

    let items = &loaded.transcript.items;
    assert!(
        items.iter().any(
            |item| matches!(item, TranscriptItem::UserMessage { text, .. } if text == "Show the README")
        ),
        "user message: {items:?}"
    );
    assert!(
        items.iter().any(|item| matches!(item, TranscriptItem::ToolCall(call) if call.id == ToolCallId::new("call_1") && call.title == "fs.read")),
        "tool call: {items:?}"
    );
    assert!(
        items.iter().any(
            |item| matches!(item, TranscriptItem::ToolCall(call) if call.status == ToolCallStatus::Completed)
        ),
        "tool result completes the call: {items:?}"
    );
    assert!(
        items.iter().any(|item| matches!(item, TranscriptItem::AgentMessage { text, .. } if text == "The README says Demo.")),
        "final answer: {items:?}"
    );
}

#[test]
fn load_child_carries_parent_link() {
    let (dir, path) = fixture();
    let loaded = source(dir.path()).load(&SourceLocation::entry(path, CHILD)).unwrap();
    assert_eq!(loaded.meta.parent, Some(SessionKey::new(AGENT_ID, MAIN)));
    assert_eq!(loaded.meta.title.as_deref(), Some("child task"), "title falls back to first prompt");
}

#[test]
fn load_unknown_session_is_not_found() {
    let (dir, path) = fixture();
    let result = source(dir.path()).load(&SourceLocation::entry(path, "nope"));
    assert!(result.is_err());
}

#[test]
fn builtin_registry_includes_primecortex() {
    let env = dirigent_history::SourceEnv::new(Some(PathBuf::from("/home/dev")));
    let sources = dirigent_history::sources::builtin(&env);
    assert!(
        sources.iter().any(|s| s.agent_id().as_str() == AGENT_ID),
        "primecortex history source registered"
    );
}
