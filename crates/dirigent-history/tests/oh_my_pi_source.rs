//! Acceptance tests for the oh-my-pi source (docs/plans/P1-history-parsers.md, task H5) against the synthetic
//! fixtures in `tests/fixtures/oh-my-pi`. Common tests C1 to C8 and the task's own tests 9 and 10.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::{Path, PathBuf};

use dirigent_history::sources::oh_my_pi::{AGENT_ID, OhMyPiSource};
use dirigent_history::{
    HistorySource, KnownStamps, ScanEntry, SessionKey, SourceEnv, SourceLocation, SourceRegistry, TokenUsage,
};
use dirigent_types::{
    AgentId, MessageId, NoticeLevel, StopReason, ToolCall, ToolCallId, ToolCallStatus, ToolContent, ToolKind,
    ToolLocation, TranscriptItem,
};
use serde_json::json;
use support::ms;

const MAIN: &str = "6d2e8f10-0000-4000-8000-000000000001";
const CONTINUATION: &str = "6d2e8f10-0000-4000-8000-000000000002";
const EDGE: &str = "6d2e8f10-0000-4000-8000-000000000003";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/oh-my-pi")
}

fn sessions() -> PathBuf {
    fixtures().join(".omp/agent/sessions")
}

fn session_file(id: &str) -> PathBuf {
    let stamp = match id {
        MAIN => "2026-03-04T08-00-00-000Z",
        CONTINUATION => "2026-03-04T10-00-00-000Z",
        _ => "2026-03-04T11-00-00-000Z",
    };
    sessions().join("-dev-demo").join(format!("{stamp}_{id}.jsonl"))
}

fn source() -> OhMyPiSource {
    OhMyPiSource::with_sessions_dir(sessions())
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
            id: MessageId::new("o02"),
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
            id: MessageId::new("o06#text"),
            text: "The repo has one README.".into(),
        },
        TranscriptItem::TurnEnded { stop_reason: StopReason::EndTurn },
    ]
}

/// C1: scan lists exactly the session files (the sidecar `notes.txt` is not one), with stamps that match.
#[test]
fn oh_my_pi_c1_scan_lists_session_files_only() {
    let entries = source().scan().unwrap();
    let found: Vec<PathBuf> = entries.iter().map(|e| e.location.path.clone()).collect();
    assert_eq!(found, [session_file(MAIN), session_file(CONTINUATION), session_file(EDGE)]);
    for e in &entries {
        assert_eq!(e.stamp.len, std::fs::metadata(&e.location.path).unwrap().len());
        assert!(e.location.entry.is_none());
    }
    assert_eq!(OhMyPiSource::with_sessions_dir("/definitely/not/here").scan().unwrap().len(), 0);
}

/// C2: every summary field of the main fixture. The title is the slot's, not the `session_info` name.
#[test]
fn oh_my_pi_c2_summary_of_main_session() {
    let e = entry(MAIN);
    let meta = source().read_meta(&e).unwrap().unwrap();
    assert_eq!(meta.key, key(MAIN));
    assert_eq!(meta.title.as_deref(), Some("OMP README pass"));
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/demo"));
    assert_eq!(meta.git_branch, None);
    assert_eq!(meta.models, ["claude-sonnet-4-5"]);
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
fn oh_my_pi_c3_load_main_transcript() {
    let loaded = source().load(&SourceLocation::file(session_file(MAIN))).unwrap();
    assert_eq!(loaded.transcript.items, main_items());
    assert_eq!(loaded.skipped_lines, 0);
}

/// C4: unknown kinds and fields, a wrongly typed usage field, one invalid line and a truncated last record.
#[test]
fn oh_my_pi_c4_edge_fixture_loads_what_it_can() {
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
}

/// C5: every byte prefix of every fixture loads and summarises without panicking; C7: `read_meta` and `load`
/// agree on the summary whenever `read_meta` returns one.
#[test]
fn oh_my_pi_c5_every_prefix_loads_and_summaries_agree() {
    let dir = tempfile::tempdir().unwrap();
    let bucket = dir.path().join("-dev-demo");
    std::fs::create_dir_all(&bucket).unwrap();
    let source = OhMyPiSource::with_sessions_dir(dir.path());
    let path = bucket.join("prefix.jsonl");
    for id in [MAIN, CONTINUATION, EDGE] {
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

/// C6: the sessions directory resolves from the home directory of the environment.
#[test]
fn oh_my_pi_c6_sessions_dir_resolves_from_home() {
    let home = SourceEnv::new(Some(PathBuf::from("/home/dev")));
    assert_eq!(OhMyPiSource::new(&home).sessions_dir(), Some(Path::new("/home/dev/.omp/agent/sessions")));
    assert_eq!(OhMyPiSource::new(&SourceEnv::new(None)).sessions_dir(), None, "no home, no store");
}

/// C7 is covered by the prefix test; C8: the registry finds the fixtures through a home directory.
#[test]
fn oh_my_pi_c8_registry_finds_fixtures_through_home() {
    let env = SourceEnv::new(Some(fixtures()));
    let registry = SourceRegistry::with_builtin_sources(&env);
    let diff = registry.refresh(&AgentId::new(AGENT_ID), &KnownStamps::new()).unwrap();
    let mut keys: Vec<String> = diff.changed.iter().map(|meta| meta.key.native_id.clone()).collect();
    keys.sort();
    assert_eq!(keys, [MAIN, CONTINUATION, EDGE]);
    assert_eq!(diff.failed.len(), 0);
}

/// Test 9: the title slot wins over the `session_info` name and over the first prompt.
#[test]
fn oh_my_pi_9_title_slot_wins() {
    let meta = source().read_meta(&entry(MAIN)).unwrap().unwrap();
    assert_eq!(meta.title.as_deref(), Some("OMP README pass"));
    assert_ne!(meta.title.as_deref(), Some("Draft rename"), "session_info is a lower-precedence name here");
    assert_ne!(
        meta.title.as_deref(),
        Some("Summarise the repo layout"),
        "the first prompt is the last resort"
    );
}

/// Test 10: a continued session has `parent` set to the session it continues; the root has none.
#[test]
fn oh_my_pi_10_continuation_sets_parent() {
    let meta = source().read_meta(&entry(CONTINUATION)).unwrap().unwrap();
    assert_eq!(meta.parent, Some(key(MAIN)));
    assert_eq!(meta.title.as_deref(), Some("Continue with the tests"));
    let root = source().read_meta(&entry(MAIN)).unwrap().unwrap();
    assert_eq!(root.parent, None);
}
