//! Acceptance tests for the `CodeBuddy` source (docs/plans/P1-history-parsers.md, task H10) against the synthetic
//! fixtures in `tests/fixtures/codebuddy/projects`.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::{Path, PathBuf};

use dirigent_history::scan::file_stamp;
use dirigent_history::sources::codebuddy::{AGENT_ID, CodeBuddySource};
use dirigent_history::{
    HistorySource, KnownStamps, ScanEntry, SessionKey, SourceEnv, SourceLocation, SourceRegistry, TokenUsage,
};
use dirigent_types::{
    AgentId, MessageId, NoticeLevel, PlanEntry, PlanEntryPriority, PlanEntryStatus, ToolCall, ToolCallId,
    ToolCallStatus, ToolContent, ToolKind, ToolLocation, TranscriptItem,
};
use serde_json::json;
use support::ms;

const SID1: &str = "0c9b2d3e-1111-4a5b-8c9d-000000000001";
const SID2: &str = "0c9b2d3e-2222-4a5b-8c9d-000000000002";
const SID3: &str = "0c9b2d3e-3333-4a5b-8c9d-000000000003";
const SID4: &str = "0c9b2d3e-4444-4a5b-8c9d-000000000004";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/codebuddy/projects")
}

fn source() -> CodeBuddySource {
    CodeBuddySource::with_projects_dir(fixtures())
}

/// Path of a fixture session file. Only `SID3` lives in the other project directory.
fn session_file(id: &str) -> PathBuf {
    let project = if id == SID3 { "-home-dev-other-proj" } else { "-home-dev-demo" };
    fixtures().join(project).join(format!("{id}.jsonl"))
}

fn entry(id: &str) -> ScanEntry {
    let path = session_file(id);
    source().scan().unwrap().into_iter().find(|entry| entry.location.path == path).unwrap()
}

/// The transcript of the main session, in order: prompts, reply, thought, two tool calls, a prompt that is not
/// injected, and a reply. The injected task notification and the reminder never appear.
fn main_items() -> Vec<TranscriptItem> {
    let read_path = "/home/dev/demo/README.md";
    vec![
        TranscriptItem::UserMessage {
            id: MessageId::new("u-1"),
            text: "Please read the README and summarise it.".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::Thought { id: MessageId::new("r-1"), text: "Need to open the README first.".into() },
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("call_1"),
            title: format!("Read {read_path}"),
            kind: ToolKind::Read,
            status: ToolCallStatus::Completed,
            content: vec![ToolContent::Text { text: "1→# Demo\n2→Hello".into() }],
            locations: vec![ToolLocation { path: read_path.into(), line: None }],
            raw_input: Some(json!({ "file_path": read_path })),
        }),
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("call_2"),
            title: "List files".into(),
            kind: ToolKind::Execute,
            status: ToolCallStatus::Completed,
            content: vec![ToolContent::Text { text: "README.md\nsrc".into() }],
            locations: Vec::new(),
            raw_input: Some(json!({ "command": "ls -1 /home/dev/demo", "description": "List files" })),
        }),
        TranscriptItem::AgentMessage {
            id: MessageId::new("a-1"),
            text: "The README introduces the Demo project.".into(),
        },
        TranscriptItem::UserMessage {
            id: MessageId::new("u-2"),
            text: "Shorter please.".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::AgentMessage {
            id: MessageId::new("a-2"),
            text: "Demo is a tiny sample project.".into(),
        },
    ]
}

/// The transcript of the edge session: a reply, a failed call (`error:` output), a plan, and a compaction notice.
/// The placeholder title, the compaction summary, the unreadable timestamp and the bad lines leave nothing behind.
fn edge_items() -> Vec<TranscriptItem> {
    vec![
        TranscriptItem::UserMessage {
            id: MessageId::new("e-1"),
            text: "Run the failing test".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::AgentMessage { id: MessageId::new("e-2"), text: "Running it now.".into() },
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("tool_e1"),
            title: "Run tests".into(),
            kind: ToolKind::Execute,
            status: ToolCallStatus::Failed,
            content: vec![ToolContent::Text { text: "error: test failed".into() }],
            locations: Vec::new(),
            raw_input: Some(json!({ "command": "cargo test", "description": "Run tests" })),
        }),
        TranscriptItem::Plan {
            entries: vec![
                PlanEntry {
                    content: "Fix parser".into(),
                    priority: PlanEntryPriority::Medium,
                    status: PlanEntryStatus::InProgress,
                },
                PlanEntry {
                    content: "Add tests".into(),
                    priority: PlanEntryPriority::Medium,
                    status: PlanEntryStatus::Pending,
                },
            ],
        },
        TranscriptItem::Notice { level: NoticeLevel::Info, text: "Context compacted".into() },
    ]
}

#[test]
fn c1_scan_lists_exactly_the_fixture_sessions() {
    let entries = source().scan().unwrap();
    let found: Vec<PathBuf> = entries.iter().map(|entry| entry.location.path.clone()).collect();
    let expected: Vec<PathBuf> = [SID1, SID2, SID4, SID3].iter().map(|id| session_file(id)).collect();
    assert_eq!(found, expected, "sub-agent transcripts, notes and other files are not sessions");
    for entry in &entries {
        let stamp = file_stamp(&entry.location.path).unwrap();
        assert_eq!(entry.stamp.len, stamp.len);
        assert_eq!(entry.stamp.modified_ms, stamp.modified_ms);
        assert!(entry.location.entry.is_none());
    }
}

#[test]
fn c1_missing_store_is_empty_not_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let found = CodeBuddySource::with_projects_dir(dir.path().join("none")).scan().unwrap();
    assert_eq!(found.len(), 0);
}

#[test]
fn c2_summary_of_the_main_session() {
    let meta = source().read_meta(&entry(SID1)).unwrap().unwrap();
    assert_eq!(meta.key, SessionKey::new(AGENT_ID, SID1));
    assert_eq!(
        meta.title.as_deref(),
        Some("Demo README summary"),
        "the user's rename beats the generated title"
    );
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/demo"));
    assert_eq!(meta.git_branch, None);
    assert_eq!(meta.models, ["GLM-5.1", "hunyuan-t1"]);
    assert_eq!(meta.model(), Some("hunyuan-t1"));
    assert_eq!(meta.created_at_ms, ms("2026-03-01T10:00:00Z"));
    assert_eq!(meta.updated_at_ms, ms("2026-03-01T10:01:04Z"));
    assert_eq!(meta.message_count, 4, "the injected task notification is not a prompt");
    // Cached prompt tokens are cache reads; the rest of the prompt is input. The sub-agent file adds nothing.
    let usage =
        TokenUsage { input_tokens: 2900, output_tokens: 190, cache_read_tokens: 500, cache_write_tokens: 0 };
    assert_eq!(meta.usage, usage);
    assert_eq!(meta.parent, None);
    assert_eq!(meta.location, entry(SID1).location);
    assert_eq!(meta.stamp, entry(SID1).stamp);
}

#[test]
fn c2_title_falls_back_to_the_project_directory_and_first_prompt() {
    let meta = source().read_meta(&entry(SID3)).unwrap().unwrap();
    assert_eq!(
        meta.cwd.as_deref(),
        Some("/home/dev/other/proj"),
        "no cwd in the records: decoded from the directory"
    );
    assert_eq!(meta.title.as_deref(), Some("Quick question about the build"));
    assert_eq!(meta.message_count, 2);
}

#[test]
fn c3_transcript_of_the_main_session() {
    let loaded = source().load(&entry(SID1).location).unwrap();
    assert_eq!(loaded.skipped_lines, 0);
    assert_eq!(loaded.transcript.items, main_items());
}

#[test]
fn c4_edge_file_skips_bad_lines_and_keeps_the_rest() {
    let loaded = source().load(&entry(SID2).location).unwrap();
    assert_eq!(loaded.skipped_lines, 2, "the non-JSON line and the truncated last record");
    assert_eq!(loaded.transcript.items, edge_items());
    assert_eq!(
        loaded.meta.title.as_deref(),
        Some("Run the failing test"),
        "the placeholder title is not shown"
    );
    assert_eq!(
        loaded.meta.usage,
        TokenUsage { input_tokens: 50, output_tokens: 7, cache_read_tokens: 0, cache_write_tokens: 0 }
    );
    assert_eq!(loaded.meta.models, ["Hunyuan-T1"]);
}

#[test]
fn c4_failed_result_fails_the_call_and_a_plain_result_completes_it() {
    let loaded = source().load(&entry(SID2).location).unwrap();
    let statuses: Vec<ToolCallStatus> = loaded
        .transcript
        .items
        .iter()
        .filter_map(|item| match item {
            TranscriptItem::ToolCall(call) => Some(call.status),
            _ => None,
        })
        .collect();
    assert_eq!(statuses, [ToolCallStatus::Failed]);
    let main = source().load(&entry(SID1).location).unwrap();
    let completed = main
        .transcript
        .items
        .iter()
        .filter(
            |item| matches!(item, TranscriptItem::ToolCall(call) if call.status == ToolCallStatus::Completed),
        )
        .count();
    assert_eq!(completed, 2);
}

/// C5: every byte prefix of every fixture loads and summarises without panicking.
#[test]
fn c5_every_prefix_of_every_fixture_loads_without_panicking() {
    let dir = tempfile::tempdir().unwrap();
    let projects = dir.path().join("projects");
    let project = projects.join("-home-dev-demo");
    std::fs::create_dir_all(&project).unwrap();
    for id in [SID1, SID2, SID4] {
        let bytes = std::fs::read(session_file(id)).unwrap();
        let file = project.join(format!("{id}.jsonl"));
        let probe = CodeBuddySource::with_projects_dir(&projects);
        for end in 0..=bytes.len() {
            std::fs::write(&file, &bytes[..end]).unwrap();
            let location = SourceLocation::file(&file);
            let loaded = probe.load(&location);
            let scanned = probe.scan().unwrap();
            let entry = scanned.iter().find(|entry| entry.location.path == file).unwrap();
            let _ = probe.read_meta(entry);
            let _ = loaded;
        }
    }
}

/// C6: the store directory resolves from the environment, with the relocation variable and the home default.
#[test]
fn c6_store_directory_follows_the_environment() {
    let home = PathBuf::from("/home/dev");
    let default = CodeBuddySource::new(&SourceEnv::new(Some(home.clone())));
    assert_eq!(default.watch_roots(), [home.join(".codebuddy").join("projects")]);

    let relocated =
        CodeBuddySource::new(&SourceEnv::new(Some(home.clone())).with_var("CODEBUDDY_CONFIG_DIR", "/srv/cb"));
    assert_eq!(relocated.watch_roots(), [PathBuf::from("/srv/cb/projects")]);

    let empty =
        CodeBuddySource::new(&SourceEnv::new(Some(home.clone())).with_var("CODEBUDDY_CONFIG_DIR", ""));
    assert_eq!(empty.watch_roots(), [home.join(".codebuddy").join("projects")], "an empty variable is unset");
}

/// C7: `read_meta` and `load` agree on the summary.
#[test]
fn c7_read_meta_and_load_agree() {
    for id in [SID1, SID2, SID3] {
        let summary = source().read_meta(&entry(id)).unwrap().unwrap();
        let loaded = source().load(&entry(id).location).unwrap();
        assert_eq!(summary, loaded.meta, "session {id}");
    }
}

/// C8: the registry finds the fixtures through the relocation variable.
#[test]
fn c8_builtin_registry_finds_the_fixtures_through_the_variable() {
    let config = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/codebuddy");
    let env = SourceEnv::new(None).with_var("CODEBUDDY_CONFIG_DIR", config);
    let registry = SourceRegistry::with_builtin_sources(&env);
    let agent = AgentId::new(AGENT_ID);
    let diff = registry.refresh(&agent, &KnownStamps::new()).unwrap();
    assert_eq!(diff.changed.len(), 3, "three sessions hold a conversation");
    assert_eq!(diff.empty.len(), 1, "the metadata-only session is empty");
    assert_eq!(diff.failed.len(), 0, "no session may fail to read");
}

/// Sub-agent transcripts are not sessions, and a change inside one maps to the session beside its directory.
#[test]
fn c9_subagent_transcript_is_not_a_session_and_locates_to_its_parent() {
    let sub = fixtures().join("-home-dev-demo").join(SID1).join("subagents").join("agent-7f3a.jsonl");
    assert!(!source().scan().unwrap().iter().any(|entry| entry.location.path == sub));
    assert_eq!(source().locate(&sub), Some(SourceLocation::file(session_file(SID1))));
    assert_eq!(source().locate(&session_file(SID2)), Some(SourceLocation::file(session_file(SID2))));
}
