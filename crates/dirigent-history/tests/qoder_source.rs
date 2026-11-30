//! Acceptance tests for the Qoder source (docs/plans/P1-history-parsers.md, task H13) against the synthetic fixture in
//! `tests/fixtures/qoder/projects`.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::{Path, PathBuf};

use dirigent_history::sources::qoder::{AGENT_ID, QoderSource};
use dirigent_history::{HistorySource, LoadedSession, ScanEntry, SourceEnv, SourceLocation, TokenUsage};
use dirigent_types::{
    MessageId, StopReason, ToolCall, ToolCallId, ToolCallStatus, ToolContent, ToolKind, ToolLocation,
    TranscriptItem,
};
use serde_json::json;

const SESSION: &str = "0b9a1c2e-5555-4a5b-8c9d-000000000005";

fn qoder_fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/qoder/projects")
}

fn session_file(projects: &Path) -> PathBuf {
    projects.join("-home-dev-demo").join(format!("{SESSION}.jsonl"))
}

fn source() -> QoderSource {
    QoderSource::with_projects_dir(qoder_fixtures())
}

fn entry() -> ScanEntry {
    let path = session_file(&qoder_fixtures());
    source().scan().unwrap().into_iter().find(|entry| entry.location.path == path).unwrap()
}

fn load_text(bytes: &[u8], dir: &Path, name: &str) -> LoadedSession {
    let projects = dir.join(name);
    let project = projects.join("-home-dev-demo");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join(format!("{SESSION}.jsonl")), bytes).unwrap();
    QoderSource::with_projects_dir(&projects)
        .load(&SourceLocation::file(project.join(format!("{SESSION}.jsonl"))))
        .unwrap()
}

#[test]
fn h13_c1_scan_lists_the_session_file_only() {
    let projects = qoder_fixtures();
    let found: Vec<PathBuf> = source().scan().unwrap().into_iter().map(|e| e.location.path).collect();
    assert_eq!(
        found,
        vec![session_file(&projects)],
        "the sub-agent transcript and the other files are not sessions"
    );
    let stamp_len = std::fs::metadata(session_file(&projects)).unwrap().len();
    assert_eq!(entry().stamp.len, stamp_len);
}

#[test]
fn h13_c1_missing_store_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let source = QoderSource::with_projects_dir(dir.path().join("absent"));
    let found = source.scan().unwrap();
    assert!(found.is_empty(), "missing store yielded {} sessions", found.len());
}

#[test]
fn h13_c2_meta_of_the_main_fixture() {
    let meta = source().read_meta(&entry()).unwrap().expect("session has messages");
    assert_eq!(meta.key.agent_id.as_str(), AGENT_ID);
    assert_eq!(meta.key.native_id, SESSION);
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/demo"));
    assert_eq!(meta.git_branch.as_deref(), Some("main"));
    assert_eq!(meta.models, vec!["qoder-auto".to_owned()]);
    assert_eq!(meta.message_count, 4, "two prompts and two replies on the active branch");
    assert_eq!(meta.parent, None);
    // Responses resp-1, resp-2 and resp-3 each counted once; the off-branch a-2 is excluded. Qoder's input_tokens
    // include the 400 cached per response, so the uncached input is 600 + 800 + 1100.
    assert_eq!(
        meta.usage,
        TokenUsage { input_tokens: 2500, output_tokens: 95, cache_read_tokens: 1200, cache_write_tokens: 0 }
    );
}

#[test]
fn h13_11_token_stats_usage_excludes_cached_input() {
    // Qoder reports cached tokens inside input_tokens (OpenAI shape): 1000/1200/1500 in with 400 cached each
    // is 600/800/1100 uncached input, and the cached 400 per response counts once as a cache read.
    let loaded = source().load(&entry().location).unwrap();
    assert_eq!(
        loaded.meta.usage,
        TokenUsage { input_tokens: 2500, output_tokens: 95, cache_read_tokens: 1200, cache_write_tokens: 0 }
    );
}

#[test]
fn h13_c7_read_meta_and_load_agree() {
    let meta = source().read_meta(&entry()).unwrap().unwrap();
    let loaded = source().load(&entry().location).unwrap();
    assert_eq!(meta.message_count, loaded.meta.message_count);
    assert_eq!(meta.usage, loaded.meta.usage);
    assert_eq!(meta.updated_at_ms, loaded.meta.updated_at_ms);
    assert_eq!(meta.created_at_ms, loaded.meta.created_at_ms);
    assert_eq!(meta.title, loaded.meta.title);
}

#[test]
fn h13_9_records_off_the_active_branch_are_absent() {
    let loaded = source().load(&entry().location).unwrap();
    let texts: Vec<String> = loaded
        .transcript
        .items
        .iter()
        .filter_map(|item| match item {
            TranscriptItem::UserMessage { text, .. } | TranscriptItem::AgentMessage { text, .. } => {
                Some(text.clone())
            }
            _ => None,
        })
        .collect();
    assert!(!texts.iter().any(|text| text.contains("Also list the tests")), "u-2 is off the branch");
    assert!(!texts.iter().any(|text| text.contains("three test files")), "a-2 is off the branch");
    assert!(texts.iter().any(|text| text.contains("two layers")), "the active leaf's reply is shown");
}

#[test]
fn h13_c3_transcript_of_the_fixture() {
    let loaded = source().load(&entry().location).unwrap();
    assert_eq!(loaded.skipped_lines, 0);
    let read = |path: &str| ToolLocation { path: path.into(), line: None };
    let read_call = |id: &str, path: &str, text: &str| {
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new(id),
            title: format!("Read {path}"),
            kind: ToolKind::Read,
            status: ToolCallStatus::Completed,
            content: vec![ToolContent::Text { text: text.into() }],
            locations: vec![read(path)],
            raw_input: Some(json!({ "file_path": path })),
        })
    };
    let expected = vec![
        TranscriptItem::UserMessage {
            id: MessageId::new("u-1"),
            text: "Summarise the README.".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::AgentMessage { id: MessageId::new("resp-1#1"), text: "Sure, reading it now.".into() },
        TranscriptItem::UserMessage {
            id: MessageId::new("u-3"),
            text: "Now check the architecture doc.".into(),
            attachments: Vec::new(),
        },
        read_call(
            "toolu_1",
            "/home/dev/demo/ARCHITECTURE.md",
            "# Architecture\nTwo layers: core and server.",
        ),
        read_call("toolu_2", "/home/dev/demo/src/lib.rs", "pub fn main() {}"),
        TranscriptItem::AgentMessage {
            id: MessageId::new("resp-3#2"),
            text: "The architecture has two layers.".into(),
        },
        TranscriptItem::TurnEnded { stop_reason: StopReason::EndTurn },
    ];
    assert_eq!(loaded.transcript.items, expected);
}

#[test]
fn h13_c5_every_prefix_loads_without_panic() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = std::fs::read(session_file(&qoder_fixtures())).unwrap();
    let full = load_text(&bytes, dir.path(), "full");
    for cut in (0..bytes.len()).step_by(13) {
        let loaded = load_text(&bytes[..cut], dir.path(), "cut");
        assert!(loaded.transcript.items.len() <= full.transcript.items.len() + 1, "prefix {cut}");
    }
}

#[test]
fn h13_c4_unknown_and_malformed_lines_are_counted_not_fatal() {
    let dir = tempfile::tempdir().unwrap();
    let text = concat!(
        "{\"type\":\"qoder-future-kind\",\"uuid\":\"x\",\"payload\":{}}\n",
        "not json\n",
        "{\"parentUuid\":null,\"uuid\":\"u-1\",\"type\":\"user\",\"timestamp\":\"2026-03-01T10:00:00.000Z\",",
        "\"message\":{\"role\":\"user\",\"content\":\"Hello\"},\"unknownField\":42}\n",
        "{\"parentUuid\":\"u-1\",\"uuid\":\"a-1\",\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[",
    );
    let loaded = load_text(text.as_bytes(), dir.path(), "edge");
    assert_eq!(loaded.skipped_lines, 2, "one invalid line and the truncated last record");
    assert!(
        loaded
            .transcript
            .items
            .iter()
            .any(|i| matches!(i, TranscriptItem::UserMessage { text, .. } if text == "Hello"))
    );
}

#[test]
fn h13_c6_the_store_follows_the_environment() {
    let home = Path::new("/home/dev");
    let env = SourceEnv::new(Some(home.to_path_buf()));
    assert_eq!(QoderSource::new(&env).projects_dir(), Some(home.join(".qoder/projects").as_path()));
    let env = env.with_var("QODER_CLI_HOME", "/opt/qhome");
    assert_eq!(QoderSource::new(&env).projects_dir(), Some(Path::new("/opt/qhome/.qoder/projects")));
    let env = env.with_var("QODER_CONFIG_DIR", "/srv/qconf");
    assert_eq!(QoderSource::new(&env).projects_dir(), Some(Path::new("/srv/qconf/projects")));
}

#[test]
fn h13_c8_builtin_registry_finds_the_fixtures() {
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("projects");
    support::copy_dir(&qoder_fixtures(), &copy);
    let env = SourceEnv::new(Some(dir.path().join("no-home"))).with_var("QODER_CONFIG_DIR", dir.path());
    let registry = dirigent_history::SourceRegistry::with_builtin_sources(&env);
    let source = registry.get(&AGENT_ID.into()).expect("qoder is registered");
    assert_eq!(source.scan().unwrap().len(), 1);
}
