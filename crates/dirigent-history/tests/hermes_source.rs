//! Acceptance tests of the Hermes source on synthetic `state.db` files built at test time (`tests/support/hermes_db.rs`).
//! The real Hermes home is never opened.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::path::{Path, PathBuf};

use dirigent_history::meta::{SessionKey, SourceLocation, SourceStamp, TokenUsage};
use dirigent_history::sources::hermes::{AGENT_ID, HermesSource};
use dirigent_history::{HistorySource, LoadedSession, SessionMeta, SourceEnv, SourceRegistry};
use dirigent_types::{
    AgentId, MessageId, StopReason, ToolCall, ToolCallId, ToolCallStatus, ToolContent, ToolKind,
    ToolLocation, TranscriptItem,
};
use serde_json::json;
use support::hermes_db::{self as db, Message, Session};

const MAIN: &str = "20260301_100000_aaaaaa";
const CHILD: &str = "20260301_110000_bbbbbb";
const ARCHIVED: &str = "20260301_120000_cccccc";
const EDGE: &str = "20260301_130000_dddddd";

/// Builds `state.db` in a fresh temporary directory. Row ids follow insertion order, so the main session's rows
/// are 1 (system, skipped), 2 (user with an image part), 3 (assistant thought and tool call), 4 (tool result),
/// 5 (final answer) and 6 (inactive, skipped).
fn fixture() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    let conn = db::create(&path);

    let mut main = Session::new(MAIN, 1_772_359_200.0);
    main.title = Some("Demo");
    main.model = Some("gpt-x");
    main.cwd = Some("/home/dev/demo");
    db::insert_session(&conn, &main);

    let mut child = Session::new(CHILD, 1_772_362_800.0);
    child.model = Some("gpt-y");
    child.parent = Some(MAIN);
    db::insert_session(&conn, &child);

    let mut archived = Session::new(ARCHIVED, 1_772_366_400.0);
    archived.archived = true;
    db::insert_session(&conn, &archived);

    db::insert_message(&conn, &Message::new(MAIN, "system", "SYSTEM PROMPT", 1_772_359_200.0));
    let prompt = "\u{0}json:[{\"type\":\"text\",\"text\":\"Show the README\"},{\"type\":\"image_url\",\"image_url\":{\"url\":\"data:image/png;base64,AAAA\"}}]";
    db::insert_message(&conn, &Message::new(MAIN, "user", prompt, 1_772_359_201.0));
    let calls = r#"[{"id":"call_1","type":"function","function":{"name":"read_file","arguments":"{\"path\":\"/home/dev/demo/README.md\"}"}}]"#;
    let mut thinking = Message::new(MAIN, "assistant", "", 1_772_359_202.0);
    thinking.reasoning = Some("Need to read it.");
    thinking.tool_calls = Some(calls);
    thinking.finish_reason = Some("tool_calls");
    db::insert_message(&conn, &thinking);
    let mut result = Message::new(MAIN, "tool", "# Demo", 1_772_359_203.0);
    result.tool_call_id = Some("call_1");
    result.tool_name = Some("read_file");
    db::insert_message(&conn, &result);
    let mut answer = Message::new(MAIN, "assistant", "The README says Demo.", 1_772_359_204.0);
    answer.finish_reason = Some("stop");
    db::insert_message(&conn, &answer);
    let mut stale = Message::new(MAIN, "user", "old", 1_772_359_205.0);
    stale.active = false;
    db::insert_message(&conn, &stale);

    db::insert_message(&conn, &Message::new(CHILD, "user", "child task", 1_772_362_801.0));
    db::insert_message(&conn, &Message::new(ARCHIVED, "user", "hidden", 1_772_366_401.0));
    drop(conn);
    (dir, path)
}

fn source(path: &Path) -> HermesSource {
    HermesSource::with_home(path.parent().unwrap())
}

fn entry_for<'a>(entries: &'a [dirigent_history::ScanEntry], id: &str) -> &'a dirigent_history::ScanEntry {
    entries.iter().find(|entry| entry.location.entry.as_deref() == Some(id)).expect("session listed")
}

/// C1: scan lists exactly the active, non-archived sessions, with stamps from their rows.
#[test]
fn c1_scan_lists_exactly_the_live_sessions_with_stamps() {
    let (_guard, path) = fixture();
    let entries = source(&path).scan().unwrap();
    let ids: Vec<_> = entries.iter().map(|e| e.location.entry.clone().unwrap()).collect();
    assert_eq!(ids, vec![MAIN.to_owned(), CHILD.to_owned()]);
    assert_eq!(entries[0].stamp, SourceStamp { len: 4, modified_ms: 1_772_359_204_000 });
    assert_eq!(entries[1].stamp, SourceStamp { len: 1, modified_ms: 1_772_362_801_000 });
    assert_eq!(entries[0].location.path, path);
}

/// C1 (missing store): no database yields an empty list, not an error.
#[test]
fn c1_a_missing_store_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let entries = HermesSource::with_home(dir.path().join("absent")).scan().unwrap();
    assert!(entries.is_empty(), "a missing store lists {entries:?}");
}

/// C2: every summary field of the main session. Timestamps are epoch seconds turned into milliseconds (13).
#[test]
fn c2_read_meta_of_the_main_session() {
    let (_guard, path) = fixture();
    let source = source(&path);
    let entries = source.scan().unwrap();
    let meta = source.read_meta(entry_for(&entries, MAIN)).unwrap().expect("has messages");
    assert_eq!(
        meta,
        SessionMeta {
            key: SessionKey::new("hermes", MAIN),
            title: Some("Demo".to_owned()),
            cwd: Some("/home/dev/demo".to_owned()),
            git_branch: None,
            models: vec!["gpt-x".to_owned()],
            created_at_ms: 1_772_359_200_000,
            updated_at_ms: 1_772_359_204_000,
            message_count: 2,
            usage: TokenUsage::default(),
            parent: None,
            location: SourceLocation::entry(&path, MAIN),
            stamp: SourceStamp { len: 4, modified_ms: 1_772_359_204_000 },
        }
    );
}

/// C2 (lineage, 11): a child session names its parent.
#[test]
fn c2_child_session_has_its_parent() {
    let (_guard, path) = fixture();
    let source = source(&path);
    let entries = source.scan().unwrap();
    let meta = source.read_meta(entry_for(&entries, CHILD)).unwrap().unwrap();
    assert_eq!(meta.parent, Some(SessionKey::new("hermes", MAIN)));
}

/// C3: the whole transcript of the main session, exactly. Inactive and system rows are absent (9), the image part
/// becomes `[image]` (12), the reasoning is a thought, the call's result completes it, and the stop ends the turn.
#[test]
fn c3_load_builds_the_exact_transcript() {
    let (_guard, path) = fixture();
    let loaded = source(&path).load(&SourceLocation::entry(&path, MAIN)).unwrap();
    assert_eq!(loaded.skipped_lines, 0);
    assert_eq!(
        loaded.transcript.items,
        vec![
            TranscriptItem::UserMessage {
                id: MessageId::new("hermes:2"),
                text: "Show the README\n\n[image]".to_owned(),
                attachments: Vec::new(),
            },
            TranscriptItem::Thought {
                id: MessageId::new("hermes:3:reasoning"),
                text: "Need to read it.".to_owned()
            },
            TranscriptItem::ToolCall(ToolCall {
                id: ToolCallId::new("call_1"),
                title: "read_file".to_owned(),
                kind: ToolKind::Read,
                status: ToolCallStatus::Completed,
                content: vec![ToolContent::Text { text: "# Demo".to_owned() }],
                locations: vec![ToolLocation { path: "/home/dev/demo/README.md".to_owned(), line: None }],
                raw_input: Some(json!({"path": "/home/dev/demo/README.md"})),
            }),
            TranscriptItem::AgentMessage {
                id: MessageId::new("hermes:5"),
                text: "The README says Demo.".to_owned(),
            },
            TranscriptItem::TurnEnded { stop_reason: StopReason::EndTurn },
        ]
    );
    assert!(!format!("{:?}", loaded.transcript.items).contains("SYSTEM PROMPT"));
    assert!(!format!("{:?}", loaded.transcript.items).contains("old"));
}

/// C7: `read_meta` and `load` agree on the summary.
#[test]
fn c7_read_meta_and_load_agree() {
    let (_guard, path) = fixture();
    let source = source(&path);
    let entries = source.scan().unwrap();
    for entry in &entries {
        let meta = source.read_meta(entry).unwrap();
        let loaded = source.load(&entry.location).unwrap();
        assert_eq!(Some(loaded.meta), meta);
    }
}

/// C4: unknown columns, a malformed tool-call payload and an orphan result: the rest loads, the bad payload is
/// counted in `skipped_lines`, and an unknown role is ignored.
#[test]
fn c4_edge_rows_load_and_bad_payloads_are_counted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    let conn = db::create(&path);
    db::insert_session(&conn, &Session::new(EDGE, 1_772_359_200.0));
    db::insert_message(&conn, &Message::new(EDGE, "user", "hi", 1_772_359_201.0));
    let mut broken = Message::new(EDGE, "assistant", "partly", 1_772_359_202.0);
    broken.tool_calls = Some("{not json");
    db::insert_message(&conn, &broken);
    db::insert_message(&conn, &Message::new(EDGE, "mystery", "unknown role", 1_772_359_203.0));
    let mut orphan = Message::new(EDGE, "tool", "late output", 1_772_359_204.0);
    orphan.tool_call_id = Some("gone");
    orphan.tool_name = Some("terminal");
    db::insert_message(&conn, &orphan);
    conn.execute("ALTER TABLE messages ADD COLUMN future_column TEXT", []).unwrap();
    drop(conn);

    let loaded = HermesSource::with_home(dir.path()).load(&SourceLocation::entry(&path, EDGE)).unwrap();
    assert_eq!(loaded.skipped_lines, 1);
    assert_eq!(loaded.meta.message_count, 2);
    assert_eq!(loaded.transcript.items.len(), 3);
}

/// Loads a database holding one session and the given message.
fn load_message(message: &Message<'_>) -> LoadedSession {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    let conn = db::create(&path);
    db::insert_session(&conn, &Session::new(EDGE, 1_772_359_200.0));
    db::insert_message(&conn, message);
    drop(conn);
    HermesSource::with_home(dir.path()).load(&SourceLocation::entry(&path, EDGE)).unwrap()
}

/// C5: every character-boundary prefix of a tool-call payload, a content value and a tool result loads without
/// panicking.
#[test]
fn c5_every_prefix_loads_without_panicking() {
    let calls = r#"[{"id":"call_1","type":"function","function":{"name":"patch","arguments":"{\"path\":\"a\",\"old_string\":\"x\",\"new_string\":\"y\"}"}}]"#;
    let prompt = "\u{0}json:[{\"type\":\"text\",\"text\":\"hi\"},{\"type\":\"image_url\",\"image_url\":{\"url\":\"data:image/png;base64,AA\"}}]";
    let result = r#"{"success": false, "error": "boom"}"#;
    for end in (0..=calls.len()).filter(|&end| calls.is_char_boundary(end)) {
        let mut message = Message::new(EDGE, "assistant", "text", 1_772_359_202.0);
        message.tool_calls = Some(&calls[..end]);
        load_message(&message);
    }
    for end in (0..=prompt.len()).filter(|&end| prompt.is_char_boundary(end)) {
        load_message(&Message::new(EDGE, "user", &prompt[..end], 1_772_359_202.0));
    }
    for end in (0..=result.len()).filter(|&end| result.is_char_boundary(end)) {
        let mut message = Message::new(EDGE, "tool", &result[..end], 1_772_359_202.0);
        message.tool_call_id = Some("call_1");
        load_message(&message);
    }
}

/// C6: the store resolves from `HERMES_HOME` verbatim (no tilde expansion), a blank value counts as unset, and
/// without a home there is no store.
#[test]
fn c6_the_store_resolves_from_the_environment() {
    let root = |env: &SourceEnv| HermesSource::new(env).watch_roots()[0].clone();
    let home = SourceEnv::new(Some(PathBuf::from("/home/dev")));
    assert_eq!(root(&home), PathBuf::from("/home/dev/.hermes/state.db"));
    assert_eq!(
        root(&home.clone().with_var("HERMES_HOME", "  /srv/hermes  ")),
        PathBuf::from("/srv/hermes/state.db")
    );
    assert_eq!(root(&home.clone().with_var("HERMES_HOME", "~/alt")), PathBuf::from("~/alt/state.db"));
    assert_eq!(
        root(&home.clone().with_var("HERMES_HOME", "   ")),
        PathBuf::from("/home/dev/.hermes/state.db")
    );
    let roots = HermesSource::new(&SourceEnv::new(None)).watch_roots();
    assert!(roots.is_empty(), "no home watches {roots:?}");
}

/// C8: the built-in registry finds the fixture through `HERMES_HOME`.
#[test]
fn c8_the_builtin_registry_finds_the_fixture_through_hermes_home() {
    let (guard, _path) = fixture();
    let env = SourceEnv::new(None).with_var("HERMES_HOME", guard.path().to_str().unwrap());
    let registry = SourceRegistry::with_builtin_sources(&env);
    let source = registry.get(&AgentId::new(AGENT_ID)).expect("hermes is registered");
    let ids: Vec<_> = source.scan().unwrap().into_iter().filter_map(|entry| entry.location.entry).collect();
    assert_eq!(ids, vec![MAIN.to_owned(), CHILD.to_owned()]);
}
