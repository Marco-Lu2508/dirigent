//! Acceptance tests for the `OpenClaw` source (docs/plans/P1-history-parsers.md, task H12) against the synthetic
//! fixtures in `tests/fixtures/openclaw/home/.openclaw/agents`. The fixture home holds two agents (`dev` and
//! `bot`), a forked session, a reset archive, an edge-case session and an empty session.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::{Path, PathBuf};

use dirigent_history::sources::openclaw::{AGENT_ID, OpenClawSource};
use dirigent_history::{
    HistorySource, LoadedSession, ScanEntry, SessionKey, SourceEnv, SourceLocation, SourceRegistry,
    TokenUsage,
};
use dirigent_types::{
    AgentId, MessageId, ToolCall, ToolCallId, ToolCallStatus, ToolContent, ToolKind, ToolLocation,
    TranscriptItem,
};
use serde_json::json;
use support::ms;

const MAIN: &str = "0b9a1c2e-5555-4a5b-8c9d-000000000005";
const RESET: &str = "0b9a1c2e-6666-4a5b-8c9d-000000000006";
const EDGE: &str = "0b9a1c2e-7777-4a5b-8c9d-000000000007";
const EMPTY: &str = "0b9a1c2e-8888-4a5b-8c9d-000000000008";
const RESET_STAMP: &str = "2026-03-02T08-00-00.000Z";

fn home() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/openclaw/home")
}

fn agents() -> PathBuf {
    home().join(".openclaw/agents")
}

fn file(agent: &str, name: &str) -> PathBuf {
    agents().join(agent).join("sessions").join(name)
}

fn main_path() -> PathBuf {
    file("dev", &format!("{MAIN}.jsonl"))
}

fn reset_path() -> PathBuf {
    file("dev", &format!("{RESET}.jsonl.reset.{RESET_STAMP}"))
}

fn edge_path() -> PathBuf {
    file("bot", &format!("{EDGE}.jsonl"))
}

fn empty_path() -> PathBuf {
    file("bot", &format!("{EMPTY}.jsonl"))
}

fn source() -> OpenClawSource {
    OpenClawSource::with_agents_dir(agents())
}

fn entry(path: &Path) -> ScanEntry {
    source().scan().unwrap().into_iter().find(|entry| entry.location.path == path).unwrap()
}

fn load(path: &Path) -> LoadedSession {
    source().load(&SourceLocation::file(path)).unwrap()
}

/// Writes `bytes` as a session file in a fresh agents directory and loads it.
fn load_bytes(dir: &Path, bytes: &[u8]) -> LoadedSession {
    let agents = dir.join("agents");
    let path = agents.join("bot").join("sessions").join("cut.jsonl");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, bytes).unwrap();
    let source = OpenClawSource::with_agents_dir(&agents);
    let entry = source.scan().unwrap().into_iter().find(|entry| entry.location.path == path).unwrap();
    source.read_meta(&entry).unwrap();
    source.load(&entry.location).unwrap()
}

#[test]
fn openclaw_1_scan_lists_session_files_only() {
    let entries = source().scan().unwrap();
    let found: Vec<PathBuf> = entries.iter().map(|entry| entry.location.path.clone()).collect();
    assert_eq!(found, vec![edge_path(), empty_path(), main_path(), reset_path()]);
    for entry in &entries {
        let metadata = std::fs::metadata(&entry.location.path).unwrap();
        assert_eq!(entry.stamp.len, metadata.len());
        assert!(entry.location.entry.is_none());
    }
}

#[test]
fn openclaw_1b_missing_store_is_empty() {
    let missing: Vec<ScanEntry> =
        OpenClawSource::with_agents_dir("/definitely/not/here/agents").scan().unwrap();
    assert_eq!(missing, Vec::<ScanEntry>::new());
}

#[test]
fn openclaw_2_summary_of_the_main_session() {
    let scanned = entry(&main_path());
    let meta = source().read_meta(&scanned).unwrap().unwrap();
    assert_eq!(meta.key, SessionKey::new(AGENT_ID, format!("dev/{MAIN}")));
    assert_eq!(meta.title.as_deref(), Some("Now list the files"));
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/demo"));
    assert_eq!(meta.git_branch, None);
    assert_eq!(meta.models, ["gpt-demo-2"]);
    assert_eq!(meta.created_at_ms, ms("2026-03-01T09:05:00Z"));
    // sessions.json holds updatedAt 1772355910000 for this session; it wins over the last record's time.
    assert_eq!(meta.updated_at_ms, 1_772_355_910_000);
    assert_eq!(meta.message_count, 2);
    assert_eq!(
        meta.usage,
        TokenUsage { input_tokens: 420, output_tokens: 45, cache_read_tokens: 150, cache_write_tokens: 0 }
    );
    assert_eq!(meta.parent, None);
    assert_eq!(meta.location, SourceLocation::file(main_path()));
    assert_eq!(meta.stamp, scanned.stamp);
}

#[test]
fn openclaw_3_load_builds_the_newest_branch_only() {
    let loaded = load(&main_path());
    assert_eq!(loaded.skipped_lines, 0);
    assert_eq!(
        loaded.transcript.items,
        vec![
            TranscriptItem::UserMessage {
                id: MessageId::new("u2"),
                text: "Now list the files".into(),
                attachments: Vec::new()
            },
            TranscriptItem::Thought { id: MessageId::new("a3#thinking0"), text: "Need a listing.".into() },
            TranscriptItem::ToolCall(ToolCall {
                id: ToolCallId::new("call_2"),
                title: "ls".into(),
                kind: ToolKind::Search,
                status: ToolCallStatus::Completed,
                content: vec![ToolContent::Text { text: "README.md\nsrc".into() }],
                locations: vec![ToolLocation { path: "/home/dev/demo".into(), line: None }],
                raw_input: Some(json!({"path": "/home/dev/demo"})),
            }),
            TranscriptItem::AgentMessage {
                id: MessageId::new("a4#1"),
                text: "The project has README.md and src.".into(),
            },
        ]
    );
}

#[test]
fn openclaw_4_edge_file_loads_what_it_can() {
    let loaded = load(&edge_path());
    assert_eq!(loaded.skipped_lines, 2, "one invalid line and one truncated last record");
    assert_eq!(
        loaded.transcript.items,
        vec![
            TranscriptItem::UserMessage {
                id: MessageId::new("u2"),
                text: "Blocks prompt".into(),
                attachments: Vec::new()
            },
            TranscriptItem::AgentMessage { id: MessageId::new("a1#1"), text: "Answer".into() },
        ]
    );
    assert_eq!(loaded.meta.title.as_deref(), Some("Blocks prompt"));
    assert_eq!(loaded.meta.cwd.as_deref(), Some("/home/dev/edge"));
    assert_eq!(loaded.meta.models, ["gpt-edge"], "a non-string model is ignored; the index supplies one");
    assert_eq!(loaded.meta.usage.input_tokens, 0, "a non-numeric usage field counts as 0");
    assert_eq!(loaded.meta.usage.output_tokens, 3);
    assert_eq!(loaded.meta.message_count, 2);
    assert_eq!(loaded.meta.created_at_ms, ms("2026-03-03T08:00:00Z"));
    assert_eq!(
        loaded.meta.updated_at_ms,
        ms("2026-03-03T08:00:10Z"),
        "an index updatedAt of the wrong type is ignored"
    );
}

#[test]
fn openclaw_5_every_truncation_loads_without_panic() {
    let dir = tempfile::tempdir().unwrap();
    for path in [main_path(), reset_path(), edge_path()] {
        let bytes = std::fs::read(&path).unwrap();
        for cut in (0..bytes.len()).step_by(13) {
            // A cut file can end in a fork; the summary and the transcript still describe the same branch.
            let loaded = load_bytes(dir.path(), &bytes[..cut]);
            let user_and_agent = loaded
                .transcript
                .items
                .iter()
                .filter(|item| {
                    matches!(item, TranscriptItem::UserMessage { .. } | TranscriptItem::AgentMessage { .. })
                })
                .count();
            assert_eq!(
                loaded.meta.message_count as usize,
                user_and_agent,
                "prefix {cut} of {}",
                path.display()
            );
        }
    }
}

#[test]
fn openclaw_6_store_resolves_from_the_home_directory() {
    let source = OpenClawSource::new(&SourceEnv::new(Some(home())));
    assert_eq!(source.agents_dir(), Some(home().join(".openclaw/agents").as_path()));
    assert_eq!(source.scan().unwrap().len(), 4);
    let unknown_home: Vec<ScanEntry> = OpenClawSource::new(&SourceEnv::new(None)).scan().unwrap();
    assert_eq!(unknown_home, Vec::<ScanEntry>::new());
}

#[test]
fn openclaw_7_read_meta_and_load_agree() {
    for path in [main_path(), reset_path(), edge_path()] {
        let scanned = entry(&path);
        let summary = source().read_meta(&scanned).unwrap();
        assert_eq!(summary, Some(load(&path).meta), "{}", path.display());
    }
    let empty = entry(&empty_path());
    assert!(source().read_meta(&empty).unwrap().is_none(), "an empty session is not listed");
    assert_eq!(load(&empty_path()).meta.message_count, 0);
}

#[test]
fn openclaw_8_registry_finds_the_fixtures_through_home() {
    let registry = SourceRegistry::with_builtin_sources(&SourceEnv::new(Some(home())));
    let source = registry.get(&AgentId::new(AGENT_ID)).unwrap();
    assert_eq!(source.scan().unwrap().len(), 4);
}

#[test]
fn openclaw_9_reset_archive_is_its_own_session() {
    let scanned = entry(&reset_path());
    let meta = source().read_meta(&scanned).unwrap().unwrap();
    assert_eq!(meta.key, SessionKey::new(AGENT_ID, format!("dev/{RESET}@reset-{RESET_STAMP}")));
    assert_eq!(meta.title.as_deref(), Some("Old question"));
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/old"));
    assert_eq!(meta.models, ["gpt-demo-1"]);
    assert_eq!(meta.created_at_ms, ms("2026-02-20T10:00:00Z"));
    assert_eq!(meta.updated_at_ms, ms("2026-02-20T10:00:05Z"));
    assert_eq!(meta.message_count, 2);
    assert_eq!(meta.usage.input_tokens, 10);
    assert_eq!(
        load(&reset_path()).transcript.items,
        vec![
            TranscriptItem::UserMessage {
                id: MessageId::new("r1"),
                text: "Old question".into(),
                attachments: Vec::new()
            },
            TranscriptItem::AgentMessage { id: MessageId::new("r2#1"), text: "Old answer".into() },
        ]
    );
}

#[test]
fn openclaw_10_changed_paths_map_to_their_session() {
    let source = source();
    assert_eq!(source.locate(&main_path()), Some(SourceLocation::file(main_path())));
    assert_eq!(source.locate(&reset_path()), Some(SourceLocation::file(reset_path())));
    assert_eq!(source.locate(&file("dev", "sessions.json")), None, "the index asks for a rescan");
    assert_eq!(source.locate(&file("dev", "notes.txt")), None);
    assert_eq!(source.locate(&agents().join("dev/sessions/nested/x.jsonl")), None);
}
