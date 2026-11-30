//! Acceptance tests for the Kimi Code source (docs/plans/P1-history-parsers.md, H11) against the synthetic fixtures in
//! `tests/fixtures/kimi-code`. Session A is a full session with a sub-agent stream beside it; session B has no index
//! line, no state file, and a damaged wire log.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};

use dirigent_history::sources::kimi_code::{AGENT_ID, KimiCodeSource};
use dirigent_history::{
    HistorySource, ScanEntry, SessionKey, SourceEnv, SourceLocation, SourceRegistry, SourceStamp, TokenUsage,
};
use dirigent_types::{
    AgentId, MessageId, ToolCall, ToolCallId, ToolCallStatus, ToolContent, ToolKind, ToolLocation,
    TranscriptItem,
};
use serde_json::json;

const SESSION_A: &str = "0b9a1c2e-5555-4a5b-8c9d-000000000005";
const SESSION_B: &str = "0b9a1c2e-6666-4a5b-8c9d-000000000006";
const BUCKET_A: &str = "wd_demo_1a2b3c";
const BUCKET_B: &str = "wd_other_4d5e6f";

fn home() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/kimi-code")
}

fn source() -> KimiCodeSource {
    KimiCodeSource::with_home_dir(home())
}

fn wire(bucket: &str, id: &str) -> PathBuf {
    home().join("sessions").join(bucket).join(id).join("agents/main/wire.jsonl")
}

fn location_a() -> SourceLocation {
    SourceLocation::file(wire(BUCKET_A, SESSION_A))
}

fn entry(bucket: &str, id: &str) -> ScanEntry {
    let path = wire(bucket, id);
    source().scan().unwrap().into_iter().find(|entry| entry.location.path == path).unwrap()
}

fn readme_locations() -> Vec<ToolLocation> {
    vec![ToolLocation { path: "/home/dev/demo/README.md".into(), line: None }]
}

fn expected_a() -> Vec<TranscriptItem> {
    vec![
        TranscriptItem::UserMessage {
            id: MessageId::new("kimi-user-1"),
            text: "Tidy the README".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::Thought { id: MessageId::new("kimi-think-2"), text: "Read the file first.".into() },
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("tc_1"),
            title: "ReadFile /home/dev/demo/README.md".into(),
            kind: ToolKind::Read,
            status: ToolCallStatus::Completed,
            content: vec![ToolContent::Text { text: "# Demo\n\nSome text.".into() }],
            locations: readme_locations(),
            raw_input: Some(json!({"path": "/home/dev/demo/README.md"})),
        }),
        TranscriptItem::AgentMessage {
            id: MessageId::new("kimi-text-3"),
            text: "The README has a typo.\n\nFixed it.".into(),
        },
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("tc_2"),
            title: "StrReplaceFile /home/dev/demo/README.md".into(),
            kind: ToolKind::Edit,
            status: ToolCallStatus::Failed,
            content: vec![ToolContent::Text { text: "edited".into() }],
            locations: readme_locations(),
            raw_input: Some(json!({"path": "/home/dev/demo/README.md"})),
        }),
        TranscriptItem::UserMessage {
            id: MessageId::new("kimi-user-4"),
            text: "Thanks\n\n[image]".into(),
            attachments: Vec::new(),
        },
    ]
}

fn expected_b() -> Vec<TranscriptItem> {
    vec![
        TranscriptItem::UserMessage {
            id: MessageId::new("kimi-user-1"),
            text: "Explain the build".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::AgentMessage {
            id: MessageId::new("kimi-text-2"),
            text: "Build runs via just.".into(),
        },
    ]
}

#[test]
fn h11_c1_scan_lists_main_wire_logs_only() {
    let entries = source().scan().unwrap();
    let found: Vec<PathBuf> = entries.iter().map(|entry| entry.location.path.clone()).collect();
    assert_eq!(
        found,
        [wire(BUCKET_A, SESSION_A), wire(BUCKET_B, SESSION_B)],
        "sub-agent streams are not sessions"
    );
    let state = home().join("sessions").join(BUCKET_A).join(SESSION_A).join("state.json");
    let wire_a = std::fs::metadata(&found[0]).unwrap().len();
    let state_len = std::fs::metadata(state).unwrap().len();
    assert_eq!(entries[0].stamp.len, wire_a + state_len, "the stamp covers state.json too");
    assert_eq!(entries[1].stamp.len, std::fs::metadata(&found[1]).unwrap().len());
    let missing = KimiCodeSource::with_home_dir("/definitely/not/here");
    assert!(missing.scan().unwrap().is_empty(), "a missing store is empty, not an error");
}

#[test]
fn h11_c2_summary_of_a_full_session() {
    let meta = source().read_meta(&entry(BUCKET_A, SESSION_A)).unwrap().unwrap();
    assert_eq!(meta.key, SessionKey::new(AGENT_ID, SESSION_A));
    assert_eq!(meta.title.as_deref(), Some("Kimi README tidy"), "state.json wins over the first prompt");
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/demo"));
    assert_eq!(meta.git_branch, None);
    assert_eq!(meta.models, ["kimi-k2.7-code"]);
    assert_eq!(meta.created_at_ms, 1_772_359_205_000);
    assert_eq!(meta.updated_at_ms, 1_772_359_208_000);
    assert_eq!(meta.message_count, 3, "two prompts and one agent message");
    let usage =
        TokenUsage { input_tokens: 140, output_tokens: 50, cache_read_tokens: 170, cache_write_tokens: 10 };
    assert_eq!(meta.usage, usage);
    assert_eq!(meta.parent, None);
    assert_eq!(meta.location, location_a());
    assert_eq!(meta.stamp, entry(BUCKET_A, SESSION_A).stamp);
}

#[test]
fn h11_c3_load_builds_the_expected_transcript() {
    let loaded = source().load(&location_a()).unwrap();
    assert_eq!(loaded.transcript.items, expected_a());
    assert_eq!(loaded.skipped_lines, 0);
}

#[test]
fn h11_c4_damaged_session_loads_what_it_can() {
    let loaded = source().load(&SourceLocation::file(wire(BUCKET_B, SESSION_B))).unwrap();
    assert_eq!(loaded.transcript.items, expected_b());
    assert_eq!(loaded.skipped_lines, 2, "the invalid line and the cut-off last record");
}

#[test]
fn h11_c5_every_byte_prefix_loads_without_panicking() {
    let dir = tempfile::tempdir().unwrap();
    let source = KimiCodeSource::with_home_dir(dir.path());
    for (bucket, id) in [(BUCKET_A, SESSION_A), (BUCKET_B, SESSION_B)] {
        let bytes = std::fs::read(wire(bucket, id)).unwrap();
        let root = dir.path().join("sessions").join(bucket).join(id).join("agents/main");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("wire.jsonl");
        for cut in 0..=bytes.len() {
            std::fs::write(&path, &bytes[..cut]).unwrap();
            let location = SourceLocation::file(path.clone());
            let entry =
                ScanEntry { location: location.clone(), stamp: SourceStamp { len: 0, modified_ms: 0 } };
            source.read_meta(&entry).unwrap();
            source.load(&location).unwrap();
        }
    }
}

#[test]
fn h11_c6_home_and_relocation_variable() {
    let env = SourceEnv::new(Some(PathBuf::from("/home/dev")));
    let default = KimiCodeSource::new(&env);
    assert_eq!(default.home_dir(), Some(Path::new("/home/dev/.kimi-code")));
    let moved = KimiCodeSource::new(&env.clone().with_var("KIMI_CODE_HOME", "~/alt"));
    assert_eq!(moved.home_dir(), Some(Path::new("/home/dev/alt")));
    let empty = KimiCodeSource::new(&env.with_var("KIMI_CODE_HOME", ""));
    assert_eq!(empty.home_dir(), Some(Path::new("/home/dev/.kimi-code")));
}

#[test]
fn h11_c7_read_meta_and_load_agree() {
    for (bucket, id) in [(BUCKET_A, SESSION_A), (BUCKET_B, SESSION_B)] {
        let found = entry(bucket, id);
        let summary = source().read_meta(&found).unwrap();
        let loaded = source().load(&found.location).unwrap();
        assert_eq!(summary, Some(loaded.meta));
    }
}

#[test]
fn h11_c8_registry_finds_the_fixtures_through_the_variable() {
    let env = SourceEnv::new(None).with_var("KIMI_CODE_HOME", home());
    let registry = SourceRegistry::with_builtin_sources(&env);
    let agent = AgentId::new(AGENT_ID);
    assert!(registry.agent_ids().contains(&agent));
    let loaded = registry.load(&agent, &location_a()).unwrap();
    assert_eq!(loaded.meta.key, SessionKey::new(AGENT_ID, SESSION_A));
}

#[test]
fn h11_9_cwd_comes_from_the_session_index() {
    assert_eq!(
        source().read_meta(&entry(BUCKET_A, SESSION_A)).unwrap().unwrap().cwd.as_deref(),
        Some("/home/dev/demo")
    );
    assert_eq!(source().read_meta(&entry(BUCKET_B, SESSION_B)).unwrap().unwrap().cwd, None);
}

#[test]
fn h11_10_model_comes_from_the_log_else_the_alias() {
    let a = source().read_meta(&entry(BUCKET_A, SESSION_A)).unwrap().unwrap();
    assert_eq!(a.models, ["kimi-k2.7-code"], "the log's model= token, not modelAlias=");
    let b = source().read_meta(&entry(BUCKET_B, SESSION_B)).unwrap().unwrap();
    assert_eq!(b.models, ["codeg-managed"], "no log: the config's alias");
}

#[test]
fn h11_11_session_without_index_line_is_listed_without_cwd() {
    let found = source().scan().unwrap();
    assert!(found.iter().any(|entry| entry.location.path == wire(BUCKET_B, SESSION_B)));
    let meta = source().read_meta(&entry(BUCKET_B, SESSION_B)).unwrap().unwrap();
    assert_eq!(meta.cwd, None);
    assert_eq!(meta.title.as_deref(), Some("Explain the build"), "the first prompt titles it");
    assert_eq!(meta.message_count, 2);
}
