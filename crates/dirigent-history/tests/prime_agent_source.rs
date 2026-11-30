//! Acceptance tests for the Prime Agent source (docs/plans/P1-history-parsers.md, task H6) against the synthetic
//! fixtures in `tests/fixtures/prime-agent`. Common tests C1 to C8 and the task's own tests 9 to 11.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::{Path, PathBuf};

use dirigent_history::sources::prime_agent::{AGENT_ID, PrimeAgentSource};
use dirigent_history::{
    HistorySource, KnownStamps, ScanEntry, SessionKey, SourceEnv, SourceLocation, SourceRegistry, TokenUsage,
};
use dirigent_types::{
    AgentId, MessageId, NoticeLevel, StopReason, ToolCall, ToolCallId, ToolCallStatus, ToolContent, ToolKind,
    ToolLocation, TranscriptItem,
};
use serde_json::json;
use support::ms;

const MAIN: &str = "0196a1f0-0000-7000-8000-000000000001";
const CONTINUATION: &str = "0196a1f0-0000-7000-8000-000000000002";
const OLD_LAYOUT: &str = "0196a1f0-0000-7000-8000-000000000003";
const EDGE: &str = "0196a1f0-0000-7000-8000-000000000004";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/prime-agent")
}

fn sessions() -> PathBuf {
    fixtures().join("prime/agent/sessions")
}

/// The flat layout sits at the root; the older layout is one bucket per cwd.
fn session_file(id: &str) -> PathBuf {
    match id {
        MAIN => sessions().join(format!("{MAIN}.jsonl")),
        CONTINUATION => sessions().join(format!("{CONTINUATION}.jsonl")),
        EDGE => sessions().join(format!("{EDGE}.jsonl")),
        _ => {
            sessions().join("--home-dev-demo--").join(format!("2026-03-04T09-00-00-000Z_{OLD_LAYOUT}.jsonl"))
        }
    }
}

fn source() -> PrimeAgentSource {
    PrimeAgentSource::with_sessions_dir(sessions())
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

fn main_items() -> Vec<TranscriptItem> {
    vec![
        TranscriptItem::UserMessage {
            id: MessageId::new("p02"),
            text: "Summarise the repo layout".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("call_1"),
            title: "read README.md".into(),
            kind: ToolKind::Read,
            status: ToolCallStatus::Completed,
            content: vec![text("# Demo\nA tiny demo repo.")],
            locations: vec![ToolLocation { path: "README.md".into(), line: None }],
            raw_input: Some(json!({"path": "README.md"})),
        }),
        TranscriptItem::AgentMessage {
            id: MessageId::new("p06#text"),
            text: "The repo has one README.".into(),
        },
        TranscriptItem::TurnEnded { stop_reason: StopReason::EndTurn },
    ]
}

/// C1: scan lists exactly the session files (the sidecar `notes.txt` is not one), in both layouts, with stamps that match.
#[test]
fn prime_agent_c1_scan_lists_session_files_only() {
    let entries = source().scan().unwrap();
    let mut found: Vec<PathBuf> = entries.iter().map(|e| e.location.path.clone()).collect();
    found.sort_unstable();
    let mut expected =
        vec![session_file(MAIN), session_file(CONTINUATION), session_file(OLD_LAYOUT), session_file(EDGE)];
    expected.sort_unstable();
    assert_eq!(found, expected);
    for e in &entries {
        assert_eq!(e.stamp.len, std::fs::metadata(&e.location.path).unwrap().len());
        assert!(e.location.entry.is_none());
    }
    assert_eq!(PrimeAgentSource::with_sessions_dir("/definitely/not/here").scan().unwrap().len(), 0);
}

/// C2: every summary field of the main fixture.
#[test]
fn prime_agent_c2_summary_of_main_session() {
    let e = entry(MAIN);
    let meta = source().read_meta(&e).unwrap().unwrap();
    assert_eq!(meta.key, key(MAIN));
    assert_eq!(meta.title.as_deref(), Some("Repo summary"));
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/demo"));
    assert_eq!(meta.git_branch.as_deref(), Some("main"));
    assert_eq!(meta.models, ["prime-model-a"]);
    assert_eq!(meta.created_at_ms, ms("2026-03-04T08:00:00Z"));
    assert_eq!(meta.updated_at_ms, ms("2026-03-04T08:00:05Z"));
    assert_eq!(meta.message_count, 2);
    assert_eq!(
        meta.usage,
        TokenUsage { input_tokens: 280, output_tokens: 27, cache_read_tokens: 40, cache_write_tokens: 0 }
    );
    assert_eq!(meta.parent, None);
    assert_eq!(meta.location, SourceLocation::file(session_file(MAIN)));
    assert_eq!(meta.stamp, e.stamp);
}

/// C3: the whole transcript of the main fixture, exactly.
#[test]
fn prime_agent_c3_load_main_transcript() {
    let loaded = source().load(&SourceLocation::file(session_file(MAIN))).unwrap();
    assert_eq!(loaded.transcript.items, main_items());
    assert_eq!(loaded.skipped_lines, 0);
}

/// C4: unknown kinds and fields, a wrongly typed branch and usage field, one invalid line and a truncated last record.
#[test]
fn prime_agent_c4_edge_fixture_loads_what_it_can() {
    let loaded = source().load(&SourceLocation::file(session_file(EDGE))).unwrap();
    assert_eq!(
        loaded.transcript.items,
        [
            TranscriptItem::UserMessage {
                id: MessageId::new("u1"),
                text: "Hello edge".into(),
                attachments: Vec::new()
            },
            TranscriptItem::AgentMessage { id: MessageId::new("a1#text"), text: "Reply".into() },
            TranscriptItem::Notice { level: NoticeLevel::Error, text: "rate limited".into() },
        ]
    );
    assert_eq!(loaded.skipped_lines, 2, "the bad line and the truncated last record");
    assert_eq!(loaded.meta.message_count, 2);
    assert_eq!(loaded.meta.usage.output_tokens, 5);
    assert_eq!(loaded.meta.git_branch, None, "a non-string branch is ignored");
}

/// C5: every byte prefix of every fixture loads and summarises without panicking; C7: `read_meta` and `load` agree.
#[test]
fn prime_agent_c5_every_prefix_loads_and_summaries_agree() {
    let dir = tempfile::tempdir().unwrap();
    let bucket = dir.path().join("--home-dev-demo--");
    std::fs::create_dir_all(&bucket).unwrap();
    let source = PrimeAgentSource::with_sessions_dir(dir.path());
    let path = dir.path().join("prefix.jsonl");
    for id in [MAIN, CONTINUATION, OLD_LAYOUT, EDGE] {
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

/// C6: the sessions directory resolves from the home default and from the relocation variable.
#[test]
fn prime_agent_c6_sessions_dir_resolves_from_home_and_variable() {
    let home = SourceEnv::new(Some(PathBuf::from("/home/dev")));
    assert_eq!(
        PrimeAgentSource::new(&home).sessions_dir(),
        Some(Path::new("/home/dev/.prime/agent/sessions"))
    );
    assert_eq!(PrimeAgentSource::new(&SourceEnv::new(None)).sessions_dir(), None, "no home, no store");
    let relocated = SourceEnv::new(Some(PathBuf::from("/home/dev")))
        .with_var("PRIME_AGENT_CODING_AGENT_DIR", "/srv/prime");
    assert_eq!(PrimeAgentSource::new(&relocated).sessions_dir(), Some(Path::new("/srv/prime/sessions")));
}

/// C7 is covered by the prefix test; C8: the registry finds the fixtures through the relocation variable.
#[test]
fn prime_agent_c8_registry_finds_fixtures_through_variable() {
    let agent_dir = fixtures().join("prime/agent");
    let env = SourceEnv::new(None).with_var("PRIME_AGENT_CODING_AGENT_DIR", agent_dir.display().to_string());
    let registry = SourceRegistry::with_builtin_sources(&env);
    let diff = registry.refresh(&AgentId::new(AGENT_ID), &KnownStamps::new()).unwrap();
    let mut keys: Vec<String> = diff.changed.iter().map(|meta| meta.key.native_id.clone()).collect();
    keys.sort();
    let mut expected = vec![MAIN, CONTINUATION, OLD_LAYOUT, EDGE];
    expected.sort_unstable();
    assert_eq!(keys, expected);
    assert_eq!(diff.failed.len(), 0);
}

/// Test 9: both layouts are listed and read; the per-cwd file takes its cwd from the header.
#[test]
fn prime_agent_9_both_layouts_are_read() {
    let meta = source().read_meta(&entry(OLD_LAYOUT)).unwrap().unwrap();
    assert_eq!(meta.key, key(OLD_LAYOUT));
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/demo"));
    assert_eq!(meta.title.as_deref(), Some("Old layout prompt"));
    assert_eq!(meta.models, ["prime-model-b"]);
    assert_eq!(meta.parent, None);
    let flat = source().read_meta(&entry(MAIN)).unwrap().unwrap();
    assert_eq!(flat.key, key(MAIN));
}

/// Test 10: `parentSession` sets `parent`; the root has none.
#[test]
fn prime_agent_10_parent_session_sets_parent() {
    let meta = source().read_meta(&entry(CONTINUATION)).unwrap().unwrap();
    assert_eq!(meta.parent, Some(key(MAIN)));
    assert_eq!(meta.title.as_deref(), Some("Continue with the tests"));
    let root = source().read_meta(&entry(MAIN)).unwrap().unwrap();
    assert_eq!(root.parent, None);
}

/// Test 11: the header's `git.branch` becomes the session's git branch.
#[test]
fn prime_agent_11_header_git_branch() {
    let meta = source().read_meta(&entry(MAIN)).unwrap().unwrap();
    assert_eq!(meta.git_branch.as_deref(), Some("main"));
    let other = source().read_meta(&entry(CONTINUATION)).unwrap().unwrap();
    assert_eq!(other.git_branch, None);
}
