//! Acceptance tests for the Cline source (docs/plans/P1-history-parsers.md, task H9) against the synthetic
//! fixtures in `tests/fixtures/cline`.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::{Path, PathBuf};

use dirigent_history::sources::cline::{AGENT_ID, ClineSource};
use dirigent_history::{
    HistorySource, KnownStamps, ScanEntry, SessionKey, SourceEnv, SourceLocation, SourceRegistry, TokenUsage,
};
use dirigent_types::{
    AgentId, MessageId, NoticeLevel, ToolCall, ToolCallId, ToolCallStatus, ToolContent, ToolKind,
    ToolLocation, TranscriptItem,
};
use serde_json::json;
use support::{copy_dir, ms};

const S1: &str = "0b9a1c2e-aaaa-4a5b-8c9d-000000000001";
const S2: &str = "0b9a1c2e-aaaa-4a5b-8c9d-000000000002";
const S3: &str = "0b9a1c2e-aaaa-4a5b-8c9d-000000000003";
const LEGACY: &str = "1772359200000";
const OPUS: &str = "anthropic/claude-opus-4-1";
const SONNET: &str = "anthropic/claude-sonnet-4-6";
const LIB: &str = "/home/dev/demo/src/lib.rs";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cline")
}

fn copy_fixtures() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    copy_dir(&fixtures(), &data);
    (dir, data)
}

fn source() -> ClineSource {
    ClineSource::with_data_dir(fixtures())
}

/// The scan entry whose path mentions `native` (a session id or the legacy task id).
fn entry_of(source: &ClineSource, native: &str) -> ScanEntry {
    source
        .scan()
        .unwrap()
        .into_iter()
        .find(|entry| entry.location.path.to_string_lossy().contains(native))
        .unwrap()
}

fn msg(id: &str) -> MessageId {
    MessageId::new(id)
}

fn at(path: &str) -> Vec<ToolLocation> {
    vec![ToolLocation { path: path.into(), line: None }]
}

fn main_session_items() -> Vec<TranscriptItem> {
    vec![
        TranscriptItem::UserMessage {
            id: msg("user-0"),
            text: "Add a unit test for parse_port".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::Thought { id: msg("msg-1#thought"), text: "Look at parse_port first.".into() },
        TranscriptItem::AgentMessage { id: msg("msg-1"), text: "I'll read the source.".into() },
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("toolu_c1"),
            title: format!("read_file {LIB}"),
            kind: ToolKind::Read,
            status: ToolCallStatus::Completed,
            content: vec![ToolContent::Text {
                text: "pub fn parse_port(s: &str) -> u16 { s.parse().unwrap() }".into(),
            }],
            locations: at(LIB),
            raw_input: Some(json!({ "path": LIB })),
        }),
        TranscriptItem::AgentMessage { id: msg("msg-3"), text: "Adding a test now.".into() },
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("toolu_c2"),
            title: format!("write_to_file {LIB}"),
            kind: ToolKind::Edit,
            status: ToolCallStatus::Failed,
            content: vec![ToolContent::Text { text: "Write failed: file is locked".into() }],
            locations: at(LIB),
            raw_input: Some(json!({ "path": LIB, "content": "#[test] fn parses() {}" })),
        }),
        TranscriptItem::AgentMessage { id: msg("msg-6"), text: "The write failed. Trying again.".into() },
        TranscriptItem::UserMessage {
            id: msg("user-7"),
            text: "Thanks, also run the tests".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::Notice { level: NoticeLevel::Info, text: "Context compacted".into() },
        TranscriptItem::Notice { level: NoticeLevel::Error, text: "API key expired.".into() },
        TranscriptItem::AgentMessage { id: msg("msg-10"), text: "Tests pass.".into() },
    ]
}

#[test]
fn c1_scan_lists_manifests_and_legacy_tasks_only() {
    let mut found: Vec<PathBuf> = source().scan().unwrap().into_iter().map(|e| e.location.path).collect();
    found.sort();
    let mut expected = vec![
        fixtures().join("sessions").join(S1).join(format!("{S1}.json")),
        fixtures().join("sessions").join(S2).join(format!("{S2}.json")),
        fixtures().join("sessions").join(S3).join(format!("{S3}.json")),
        fixtures().join("tasks").join(LEGACY).join("api_conversation_history.json"),
    ];
    expected.sort();
    assert_eq!(found, expected, "teammate files and the compaction sidecar are not sessions");
    let missing = ClineSource::with_data_dir("/definitely/not/here").scan().unwrap();
    assert!(missing.is_empty(), "a missing store is an empty list");
}

#[test]
fn c2_summary_of_the_main_session() {
    let entry = entry_of(&source(), S1);
    let meta = source().read_meta(&entry).unwrap().unwrap();
    assert_eq!(meta.key, SessionKey::new(AGENT_ID, S1));
    assert_eq!(meta.title.as_deref(), Some("Add parse_port test"), "the metadata title wins");
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/demo"));
    assert_eq!(meta.git_branch.as_deref(), Some("feature/port"));
    assert_eq!(meta.models, [SONNET, OPUS]);
    assert_eq!(meta.model(), Some(OPUS));
    assert_eq!(meta.created_at_ms, ms("2026-03-01T10:00:00Z"));
    assert_eq!(meta.updated_at_ms, ms("2026-03-01T10:00:30Z"));
    assert_eq!(meta.message_count, 6);
    let usage = TokenUsage {
        input_tokens: 4500,
        output_tokens: 290,
        cache_read_tokens: 800,
        cache_write_tokens: 300,
    };
    assert_eq!(meta.usage, usage);
    assert_eq!(meta.parent, None);
    assert_eq!(meta.location, entry.location);
    assert_eq!(meta.stamp, entry.stamp);
}

#[test]
fn c3_transcript_of_the_main_session() {
    let loaded = source().load(&entry_of(&source(), S1).location).unwrap();
    assert_eq!(loaded.skipped_lines, 0);
    assert_eq!(loaded.transcript.items, main_session_items());
}

#[test]
fn c4_edge_file_skips_what_it_cannot_read() {
    let loaded = source().load(&entry_of(&source(), S3).location).unwrap();
    assert_eq!(loaded.skipped_lines, 1, "the bare number is not a message; the rest is read");
    assert_eq!(
        loaded.transcript.items,
        vec![
            TranscriptItem::UserMessage { id: msg("user-2"), text: "Hello".into(), attachments: Vec::new() },
            TranscriptItem::AgentMessage { id: msg("msg-3"), text: "Hi".into() },
        ]
    );
    assert_eq!(loaded.meta.cwd.as_deref(), Some("/home/dev/edge"));
    assert_eq!(loaded.meta.usage, TokenUsage { output_tokens: 5, ..TokenUsage::default() });
    assert_eq!(loaded.meta.message_count, 2);
}

#[test]
fn c4b_truncated_messages_file_loads_as_empty_and_counts_one_skip() {
    let (_guard, data) = copy_fixtures();
    let file = data.join("sessions").join(S1).join(format!("{S1}.messages.json"));
    let full = std::fs::read(&file).unwrap();
    std::fs::write(&file, &full[..full.len() / 2]).unwrap();
    let source = ClineSource::with_data_dir(&data);
    let loaded = source.load(&entry_of(&source, S1).location).unwrap();
    assert_eq!(loaded.skipped_lines, 1);
    assert!(loaded.transcript.items.is_empty(), "items: {:?}", loaded.transcript.items);
}

#[test]
fn c5_every_byte_prefix_loads_and_summarises_without_panicking() {
    let (_guard, data) = copy_fixtures();
    let files = [
        format!("sessions/{S1}/{S1}.json"),
        format!("sessions/{S1}/{S1}.messages.json"),
        format!("sessions/{S3}/{S3}.messages.json"),
        format!("tasks/{LEGACY}/api_conversation_history.json"),
        "state/taskHistory.json".to_owned(),
    ];
    for relative in files {
        let file = data.join(&relative);
        let full = std::fs::read(&file).unwrap();
        for end in 0..full.len() {
            std::fs::write(&file, &full[..end]).unwrap();
            let source = ClineSource::with_data_dir(&data);
            for entry in source.scan().unwrap() {
                let _ = source.read_meta(&entry);
                let _ = source.load(&entry.location);
            }
        }
        std::fs::write(&file, &full).unwrap();
    }
}

#[test]
fn c6_store_directory_resolves_from_the_environment() {
    let home = SourceEnv::new(Some(PathBuf::from("/home/dev")));
    assert_eq!(ClineSource::new(&home).data_dir(), Some(Path::new("/home/dev/.cline/data")));
    let env = home.clone().with_var("CLINE_DIR", " ~/alt ");
    assert_eq!(ClineSource::new(&env).data_dir(), Some(Path::new("/home/dev/alt/data")));
    let env = env.with_var("CLINE_DATA_DIR", "  /srv/cline-data  ");
    assert_eq!(ClineSource::new(&env).data_dir(), Some(Path::new("/srv/cline-data")));
    let env = home.with_var("CLINE_DATA_DIR", "   ");
    assert_eq!(ClineSource::new(&env).data_dir(), Some(Path::new("/home/dev/.cline/data")));
}

#[test]
fn c7_read_meta_and_load_agree() {
    let source = source();
    for native in [S1, S3, LEGACY] {
        let entry = entry_of(&source, native);
        let meta = source.read_meta(&entry).unwrap().unwrap();
        assert_eq!(meta, source.load(&entry.location).unwrap().meta, "{native}");
    }
}

#[test]
fn c8_registry_finds_the_fixtures_through_the_relocation_variable() {
    let env = SourceEnv::new(None).with_var("CLINE_DATA_DIR", fixtures().into_os_string());
    let registry = SourceRegistry::with_builtin_sources(&env);
    let agent = AgentId::new(AGENT_ID);
    assert!(registry.get(&agent).is_some(), "cline is registered");
    let diff = registry.refresh(&agent, &KnownStamps::new()).unwrap();
    assert_eq!(diff.changed.len(), 3, "S1, S3 and the legacy task hold conversations");
    assert_eq!(diff.empty.len(), 1, "S2 has no messages file");
    assert!(diff.failed.is_empty(), "{:?}", diff.failed);
}

#[test]
fn c9_teammate_files_and_sidecars_are_not_sessions() {
    let entries = source().scan().unwrap();
    assert!(
        entries.iter().all(|entry| !entry.location.path.to_string_lossy().contains("teammate")),
        "a teammate's transcript is never a session"
    );
    let loaded = source().load(&entry_of(&source(), S1).location).unwrap();
    assert_eq!(loaded.meta.usage.input_tokens, 4500, "the teammate's 9999 input tokens are not counted");
}

#[test]
fn c10_environment_details_and_hook_context_are_removed() {
    let loaded = source().load(&entry_of(&source(), S1).location).unwrap();
    for item in &loaded.transcript.items {
        if let TranscriptItem::UserMessage { text, .. } = item {
            assert!(!text.contains("environment_details") && !text.contains("cwd:"), "{text}");
        }
    }
    let text = format!("{:?}", loaded.transcript.items);
    assert!(!text.contains("Hook context"), "system-role messages are not shown");
}

#[test]
fn c11_legacy_task_takes_its_title_from_task_history() {
    let source = source();
    let loaded = source.load(&entry_of(&source, LEGACY).location).unwrap();
    assert_eq!(loaded.meta.key, SessionKey::new(AGENT_ID, LEGACY));
    assert_eq!(loaded.meta.title.as_deref(), Some("Explain the build script"));
    assert_eq!(loaded.meta.cwd.as_deref(), Some("/home/dev/legacy"));
    assert_eq!(loaded.meta.models, ["claude-3-7-sonnet"]);
    assert_eq!(
        loaded.meta.usage,
        TokenUsage { input_tokens: 500, output_tokens: 60, cache_read_tokens: 400, cache_write_tokens: 0 }
    );
    assert_eq!(loaded.meta.created_at_ms, 1_772_359_200_000);
    assert_eq!(loaded.meta.updated_at_ms, 1_772_359_210_000);
    assert_eq!(
        loaded.transcript.items,
        vec![
            TranscriptItem::UserMessage {
                id: msg("user-0"),
                text: "Explain the build script".into(),
                attachments: Vec::new()
            },
            TranscriptItem::AgentMessage {
                id: msg("msg-1"),
                text: "The build script compiles the crate.".into()
            },
        ]
    );
}

#[test]
fn c12_a_compaction_becomes_the_compaction_notice() {
    let loaded = source().load(&entry_of(&source(), S1).location).unwrap();
    let notices = loaded
        .transcript
        .items
        .iter()
        .filter(|item| matches!(item, TranscriptItem::Notice { level: NoticeLevel::Info, text } if text == "Context compacted"))
        .count();
    assert_eq!(notices, 1);
    let shown = loaded.transcript.items.iter().any(
        |item| matches!(item, TranscriptItem::AgentMessage { text, .. } if text.contains("earlier work")),
    );
    assert!(!shown, "the summary is model context, not a reply");
}

#[test]
fn c13_a_session_without_messages_file_is_listed_as_empty() {
    let source = source();
    let entry = entry_of(&source, S2);
    assert_eq!(source.read_meta(&entry).unwrap(), None);
    let loaded = source.load(&entry.location).unwrap();
    assert!(loaded.transcript.items.is_empty(), "items: {:?}", loaded.transcript.items);
    assert_eq!(loaded.meta.title.as_deref(), Some("Fix the README"));
    assert_eq!(loaded.meta.models, [SONNET]);
    assert_eq!(loaded.meta.created_at_ms, ms("2026-03-01T11:00:00Z"));
}

#[test]
fn locations_outside_the_store_are_not_found() {
    let location = SourceLocation::file("/etc/passwd");
    assert!(matches!(source().load(&location), Err(dirigent_history::HistoryError::NotFound(_))));
    let inside = SourceLocation::entry(entry_of(&source(), S1).location.path, "x");
    assert!(source().load(&inside).is_err());
}
