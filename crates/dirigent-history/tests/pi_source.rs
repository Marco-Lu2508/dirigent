//! Acceptance tests for the pi source (docs/plans/P1-history-parsers.md, task H4) against the synthetic fixtures in
//! `tests/fixtures/pi`. Common tests C1 to C8 and the task's own tests 9 to 12.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::{Path, PathBuf};

use dirigent_history::sources::pi::{AGENT_ID, PiSource};
use dirigent_history::{
    HistorySource, KnownStamps, ScanEntry, SessionKey, SourceEnv, SourceLocation, SourceRegistry, TokenUsage,
};
use dirigent_types::{
    AgentId, MessageId, NoticeLevel, StopReason, ToolCall, ToolCallId, ToolCallStatus, ToolContent, ToolKind,
    ToolLocation, TranscriptItem,
};
use serde_json::{Value, json};
use support::ms;

const MAIN: &str = "5c1d7e00-0000-4000-8000-000000000001";
const EDGE: &str = "5c1d7e00-0000-4000-8000-000000000002";
const EMPTY: &str = "5c1d7e00-0000-4000-8000-000000000003";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pi")
}

fn sessions() -> PathBuf {
    fixtures().join("agent/sessions")
}

fn session_file(id: &str) -> PathBuf {
    let stamp = match id {
        MAIN => "2026-03-03T08-00-00-000Z",
        EDGE => "2026-03-03T09-00-00-000Z",
        _ => "2026-03-03T10-00-00-000Z",
    };
    sessions().join("--home-dev-demo--").join(format!("{stamp}_{id}.jsonl"))
}

fn source() -> PiSource {
    PiSource::with_sessions_dir(sessions())
}

fn entry(id: &str) -> ScanEntry {
    let path = session_file(id);
    source().scan().unwrap().into_iter().find(|e| e.location.path == path).unwrap()
}

fn key(id: &str) -> SessionKey {
    SessionKey::new(AGENT_ID, id)
}

fn text(value: &str) -> ToolContent {
    ToolContent::Text { text: value.to_owned() }
}

fn loc(path: &str) -> ToolLocation {
    ToolLocation { path: path.to_owned(), line: None }
}

#[allow(clippy::too_many_arguments)]
fn call(
    id: &str,
    title: &str,
    kind: ToolKind,
    locations: Vec<ToolLocation>,
    input: Value,
    content: Vec<ToolContent>,
) -> TranscriptItem {
    TranscriptItem::ToolCall(ToolCall {
        id: ToolCallId::new(id),
        title: title.to_owned(),
        kind,
        status: ToolCallStatus::Completed,
        content,
        locations,
        raw_input: Some(input),
    })
}

fn main_items() -> Vec<TranscriptItem> {
    vec![
        TranscriptItem::UserMessage {
            id: MessageId::new("p02"),
            text: "Read the README and fix the typo".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::Thought { id: MessageId::new("p03#thought"), text: "Plan: read README".into() },
        call(
            "call_1",
            "read README.md",
            ToolKind::Read,
            vec![loc("README.md")],
            json!({"path": "README.md"}),
            vec![text("# Demo\nteh typo")],
        ),
        TranscriptItem::AgentMessage { id: MessageId::new("p06#text"), text: "Fixing the typo.".into() },
        call(
            "call_2",
            "edit README.md",
            ToolKind::Edit,
            vec![loc("README.md")],
            json!({"path": "README.md", "oldText": "teh", "newText": "the"}),
            vec![text("Successfully replaced 1 block(s) in README.md.")],
        ),
        call(
            "bash-bx1",
            "cargo test",
            ToolKind::Execute,
            vec![],
            json!({"command": "cargo test"}),
            vec![text("ok")],
        ),
        TranscriptItem::AgentMessage {
            id: MessageId::new("p10#text"),
            text: "Fixed the typo and tests pass.".into(),
        },
        TranscriptItem::TurnEnded { stop_reason: StopReason::EndTurn },
    ]
}

/// C1: scan lists exactly the session files, with stamps that match the files.
#[test]
fn h4_1_scan_lists_session_files_only() {
    let entries = source().scan().unwrap();
    let found: Vec<PathBuf> = entries.iter().map(|e| e.location.path.clone()).collect();
    assert_eq!(found, [session_file(MAIN), session_file(EDGE), session_file(EMPTY)]);
    for e in &entries {
        assert_eq!(e.stamp.len, std::fs::metadata(&e.location.path).unwrap().len());
        assert!(e.location.entry.is_none());
    }
    assert_eq!(PiSource::with_sessions_dir("/definitely/not/here").scan().unwrap().len(), 0);
}

/// C2: every summary field of the main fixture.
#[test]
fn h4_2_summary_of_main_session() {
    let e = entry(MAIN);
    let meta = source().read_meta(&e).unwrap().unwrap();
    assert_eq!(meta.key, key(MAIN));
    assert_eq!(meta.title.as_deref(), Some("Demo README fix"), "the last session_info wins");
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/demo"));
    assert_eq!(meta.git_branch, None);
    assert_eq!(meta.models, ["claude-sonnet-4-6"]);
    assert_eq!(meta.created_at_ms, ms("2026-03-03T08:00:00Z"));
    assert_eq!(meta.updated_at_ms, ms("2026-03-03T08:00:09Z"));
    assert_eq!(meta.message_count, 3);
    assert_eq!(
        meta.usage,
        TokenUsage { input_tokens: 450, output_tokens: 90, cache_read_tokens: 50, cache_write_tokens: 0 }
    );
    assert_eq!(meta.parent, None);
    assert_eq!(meta.location, SourceLocation::file(session_file(MAIN)));
    assert_eq!(meta.stamp, e.stamp);
}

/// C3: the whole transcript of the main fixture, plus test 9 (the abandoned branch is absent).
#[test]
fn h4_3_load_main_transcript_and_drop_abandoned_branch() {
    let loaded = source().load(&SourceLocation::file(session_file(MAIN))).unwrap();
    assert_eq!(loaded.transcript.items, main_items());
    assert_eq!(loaded.skipped_lines, 0);
    let debug = format!("{:?}", loaded.transcript.items);
    assert!(!debug.contains("Old answer"), "entries off the active branch are absent");
}

/// Test 11: a bash execution is an Execute tool call with its output and exit status.
#[test]
fn h4_11_bash_execution_is_an_execute_call_with_output() {
    let loaded = source().load(&SourceLocation::file(session_file(MAIN))).unwrap();
    let bash = loaded.transcript.items.iter().find_map(|item| match item {
        TranscriptItem::ToolCall(call) if call.kind == ToolKind::Execute => Some(call),
        _ => None,
    });
    let bash = bash.expect("an Execute call");
    assert_eq!(bash.title, "cargo test");
    assert_eq!(bash.status, ToolCallStatus::Completed);
    assert_eq!(bash.content, [text("ok")]);
}

/// C4: unknown kinds, unknown and wrongly typed fields, a bad line and a truncated last record.
#[test]
fn h4_4_edge_fixture_loads_what_it_can() {
    let loaded = source().load(&SourceLocation::file(session_file(EDGE))).unwrap();
    assert_eq!(
        loaded.transcript.items,
        [
            TranscriptItem::UserMessage {
                id: MessageId::new("u1"),
                text: "Hello edge".into(),
                attachments: Vec::new()
            },
            TranscriptItem::AgentMessage { id: MessageId::new("a1#text"), text: "Reply one".into() },
            TranscriptItem::Notice { level: NoticeLevel::Error, text: "rate limited".into() },
        ]
    );
    assert_eq!(loaded.skipped_lines, 2, "the bad line and the truncated last record");
    assert_eq!(loaded.meta.message_count, 2);
    assert_eq!(loaded.meta.usage.output_tokens, 5);
}

/// C5: every byte prefix of every fixture loads and summarises without panicking; C7: `read_meta` and `load`
/// agree on the summary whenever `read_meta` returns one.
#[test]
fn h4_5_every_prefix_loads_and_summaries_agree() {
    let dir = tempfile::tempdir().unwrap();
    let bucket = dir.path().join("--home-dev-demo--");
    std::fs::create_dir_all(&bucket).unwrap();
    let source = PiSource::with_sessions_dir(dir.path());
    let path = bucket.join("prefix.jsonl");
    for id in [MAIN, EDGE, EMPTY] {
        let bytes = std::fs::read(session_file(id)).unwrap();
        for cut in 0..=bytes.len() {
            std::fs::write(&path, &bytes[..cut]).unwrap();
            let entries = source.scan().unwrap();
            assert_eq!(entries.len(), 1, "one prefix file");
            let summary = source.read_meta(&entries[0]);
            let loaded = source.load(&SourceLocation::file(&path));
            assert!(summary.is_ok() && loaded.is_ok(), "prefix {cut} of {id}");
            if let Some(meta) = summary.unwrap() {
                assert_eq!(meta, loaded.unwrap().meta, "prefix {cut} of {id}");
            }
        }
    }
}

/// C6: the sessions directory resolves from the injected environment: the home default, the agent-dir relocation,
/// the session-dir variable, and an absolute `sessionDir` in settings.json (test 12: a relative one is ignored).
#[test]
fn h4_6_sessions_dir_resolves_from_env() {
    let home = SourceEnv::new(Some(PathBuf::from("/home/dev")));
    assert_eq!(
        PiSource::new(&home).sessions_dir(),
        Some(Path::new("/home/dev/.pi/agent/sessions")),
        "home default"
    );
    let relocated = home.clone().with_var("PI_CODING_AGENT_DIR", "~/alt-agent");
    assert_eq!(PiSource::new(&relocated).sessions_dir(), Some(Path::new("/home/dev/alt-agent/sessions")));
    let direct = relocated.with_var("PI_CODING_AGENT_SESSION_DIR", "/data/pi");
    assert_eq!(PiSource::new(&direct).sessions_dir(), Some(Path::new("/data/pi")));

    let absolute =
        SourceEnv::new(None).with_var("PI_CODING_AGENT_DIR", fixtures().join("settings/absolute/agent"));
    assert_eq!(PiSource::new(&absolute).sessions_dir(), Some(Path::new("/srv/pi-sessions")));

    let relative =
        SourceEnv::new(None).with_var("PI_CODING_AGENT_DIR", fixtures().join("settings/relative/agent"));
    assert_eq!(
        PiSource::new(&relative).sessions_dir(),
        Some(fixtures().join("settings/relative/agent/sessions").as_path()),
        "a relative sessionDir is ignored"
    );
}

/// C8: the registry finds the fixtures through the relocation variable, and the empty header-only file is `empty`.
#[test]
fn h4_8_registry_finds_fixtures_through_the_env() {
    let env = SourceEnv::new(None).with_var("PI_CODING_AGENT_DIR", fixtures().join("agent"));
    let registry = SourceRegistry::with_builtin_sources(&env);
    let diff = registry.refresh(&AgentId::new(AGENT_ID), &KnownStamps::new()).unwrap();
    let mut keys: Vec<String> = diff.changed.iter().map(|meta| meta.key.native_id.clone()).collect();
    keys.sort();
    assert_eq!(keys, [MAIN, EDGE]);
    assert_eq!(diff.empty.len(), 1);
    assert_eq!(diff.failed.len(), 0);
}
