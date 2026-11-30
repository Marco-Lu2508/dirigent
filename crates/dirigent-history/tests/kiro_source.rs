//! Acceptance tests for the Kiro source (docs/plans/P1-history-parsers.md, task H7) against the synthetic fixtures in
//! `tests/fixtures/kiro`.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::{Path, PathBuf};

use dirigent_history::sources::kiro::{AGENT_ID, KiroSource};
use dirigent_history::{HistorySource, ScanEntry, SessionKey, SourceEnv, SourceLocation, TokenUsage};
use dirigent_types::{
    MessageId, NoticeLevel, ToolCall, ToolCallId, ToolCallStatus, ToolContent, ToolKind, ToolLocation,
    TranscriptItem,
};
use serde_json::{Value, json};
use support::ms;

/// Session with a rename-free title, a tool call, a compaction and a `/clear`.
const MAIN: &str = "0b9a1c2e-5555-4a5b-8c9d-000000000005";
/// Session with a repeated cancelled prompt and a `ResetTo`.
const CANCELLED: &str = "0b9a1c2e-6666-4a5b-8c9d-000000000006";
/// Edge cases: an unknown kind, unknown fields, a wrongly typed field, an invalid line and a truncated last line.
const EDGE: &str = "0b9a1c2e-7777-4a5b-8c9d-000000000007";

fn fixtures_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/kiro")
}

/// The synthetic `sessions/cli` directory checked into the repository.
fn sessions() -> PathBuf {
    fixtures_root().join("sessions/cli")
}

fn source() -> KiroSource {
    KiroSource::with_sessions_dir(sessions())
}

/// Path of a fixture's event log.
fn log_of(id: &str) -> PathBuf {
    sessions().join(format!("{id}.jsonl"))
}

/// The scan entry of a fixture session.
fn entry(id: &str) -> ScanEntry {
    source().scan().unwrap().into_iter().find(|entry| entry.location.path == log_of(id)).unwrap()
}

fn file_loc(path: &str) -> ToolLocation {
    ToolLocation { path: path.into(), line: None }
}

/// A tool call item with every field spelled out.
fn call(
    id: &str,
    title: &str,
    kind: ToolKind,
    status: ToolCallStatus,
    content: Vec<ToolContent>,
    locations: Vec<ToolLocation>,
    raw_input: Option<Value>,
) -> TranscriptItem {
    TranscriptItem::ToolCall(ToolCall {
        id: ToolCallId::new(id),
        title: title.into(),
        kind,
        status,
        content,
        locations,
        raw_input,
    })
}

fn user(id: &str, text: &str) -> TranscriptItem {
    TranscriptItem::UserMessage { id: MessageId::new(id), text: text.into(), attachments: Vec::new() }
}

fn agent_text(id: &str, text: &str) -> TranscriptItem {
    TranscriptItem::AgentMessage { id: MessageId::new(id), text: text.into() }
}

fn text(value: &str) -> ToolContent {
    ToolContent::Text { text: value.into() }
}

// ---- C1: scan ----

#[test]
fn h7_c1_scan_lists_the_three_sessions_only() {
    let entries = source().scan().unwrap();
    let found: Vec<PathBuf> = entries.iter().map(|entry| entry.location.path.clone()).collect();
    assert_eq!(
        found,
        [log_of(MAIN), log_of(CANCELLED), log_of(EDGE)],
        "sorted by path; lock files and task dirs are not sessions"
    );
    for entry in &entries {
        let log = std::fs::metadata(&entry.location.path).unwrap().len();
        let json = std::fs::metadata(entry.location.path.with_extension("json")).unwrap().len();
        assert_eq!(entry.stamp.len, log + json, "the stamp covers the log and its metadata");
        assert!(entry.location.entry.is_none());
    }
}

#[test]
fn h7_c1_a_missing_store_is_empty() {
    let missing = KiroSource::with_sessions_dir(fixtures_root().join("no-such-dir"));
    assert!(missing.scan().unwrap().is_empty(), "no sessions in a missing store");
}

// ---- C2: summary of the main fixture ----

#[test]
fn h7_c2_summary_of_the_main_session() {
    let meta = source().read_meta(&entry(MAIN)).unwrap().unwrap();
    assert_eq!(meta.key, SessionKey::new(AGENT_ID, MAIN));
    assert_eq!(meta.title.as_deref(), Some("Fix the README typo"), "the metadata title wins");
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/demo"));
    assert_eq!(meta.git_branch, None, "Kiro records no branch");
    assert_eq!(meta.models, ["claude-sonnet-4.5"], "the model comes from rts_model_state");
    assert_eq!(meta.created_at_ms, ms("2026-03-01T10:00:00Z"), "the first prompt");
    assert_eq!(meta.updated_at_ms, ms("2026-03-01T12:00:30Z"), "the metadata's update time is newer");
    assert_eq!(meta.message_count, 7, "four user messages and three agent texts");
    assert_eq!(meta.usage, TokenUsage::default(), "the log holds no token counts");
    assert_eq!(meta.parent, None);
    assert_eq!(meta.location, entry(MAIN).location);
    assert_eq!(meta.stamp, entry(MAIN).stamp);
}

// ---- C3: the whole transcript of the main fixture ----

#[test]
fn h7_c3_transcript_of_the_main_session() {
    let loaded = source().load(&entry(MAIN).location).unwrap();
    assert_eq!(loaded.skipped_lines, 0);
    let readme = "/home/dev/demo/README.md";
    let expected = vec![
        user("p-01", "Please read the README and fix the typo."),
        TranscriptItem::Thought {
            id: MessageId::new("r-01#1"),
            text: "The README is short; read it first.".into(),
        },
        call(
            "tu-1",
            &format!("Read {readme}"),
            ToolKind::Read,
            ToolCallStatus::Completed,
            vec![text("# Demo\n\nA teh example.")],
            vec![file_loc(readme)],
            Some(
                json!({"operations": [{"mode": "Line", "path": readme}], "__tool_use_purpose": "read the readme"}),
            ),
        ),
        agent_text("r-02#1", "The README has a typo: teh."),
        call(
            "tu-2",
            &format!("Edit {readme}"),
            ToolKind::Edit,
            ToolCallStatus::Completed,
            vec![ToolContent::Diff {
                path: readme.into(),
                old_text: Some("teh".into()),
                new_text: "the".into(),
            }],
            vec![file_loc(readme)],
            Some(json!({"command": "strReplace", "path": readme, "oldStr": "teh", "newStr": "the"})),
        ),
        agent_text("r-03#1", "Fixed it. Running the tests."),
        call(
            "tu-3",
            "cargo test",
            ToolKind::Execute,
            ToolCallStatus::Failed,
            vec![text("1 test failed")],
            vec![],
            Some(json!({"command": "cargo test"})),
        ),
        TranscriptItem::Notice { level: NoticeLevel::Info, text: "Context compacted".into() },
        user("p-02", "Thanks, now commit it."),
        user("cl-01", "/clear"),
        user("p-03", "Start over: what is in src/main.rs?"),
        agent_text("r-04#1", "It prints hello."),
    ];
    assert_eq!(loaded.transcript.items, expected);
}

// ---- C6: the store directory and its relocation variable ----

#[test]
fn h7_c6_the_store_resolves_from_kiro_home_or_the_home_default() {
    let home = SourceEnv::new(Some(PathBuf::from("/home/dev")));
    assert_eq!(KiroSource::new(&home).sessions_dir(), Some(Path::new("/home/dev/.kiro/sessions/cli")));
    let relocated = home.clone().with_var("KIRO_HOME", "/srv/kiro");
    assert_eq!(KiroSource::new(&relocated).sessions_dir(), Some(Path::new("/srv/kiro/sessions/cli")));
    let empty = home.with_var("KIRO_HOME", "");
    assert_eq!(KiroSource::new(&empty).sessions_dir(), Some(Path::new("/home/dev/.kiro/sessions/cli")));
    assert_eq!(KiroSource::new(&SourceEnv::new(None)).sessions_dir(), None);
}

// ---- C7: read_meta and load agree ----

#[test]
fn h7_c7_read_meta_and_load_agree_on_the_summary() {
    for id in [MAIN, CANCELLED, EDGE] {
        let scan_entry = entry(id);
        let summary = source().read_meta(&scan_entry).unwrap().unwrap();
        let loaded = source().load(&scan_entry.location).unwrap();
        assert_eq!(summary, loaded.meta, "{id}");
        let messages = loaded
            .transcript
            .items
            .iter()
            .filter(|item| {
                matches!(item, TranscriptItem::UserMessage { .. } | TranscriptItem::AgentMessage { .. })
            })
            .count();
        assert_eq!(usize::try_from(summary.message_count).unwrap(), messages, "{id}");
    }
}

// ---- Kiro's own rules: /clear, repeated cancelled prompts, the stamp, the model ----

#[test]
fn h7_9_clear_is_a_user_message_and_nothing_before_it_is_dropped() {
    let loaded = source().load(&entry(MAIN).location).unwrap();
    let users: Vec<String> = loaded
        .transcript
        .items
        .iter()
        .filter_map(|item| match item {
            TranscriptItem::UserMessage { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        users,
        [
            "Please read the README and fix the typo.",
            "Thanks, now commit it.",
            "/clear",
            "Start over: what is in src/main.rs?"
        ]
    );
    let calls =
        loaded.transcript.items.iter().filter(|item| matches!(item, TranscriptItem::ToolCall(_))).count();
    assert_eq!(calls, 3, "the three tool calls before the /clear stay");
}

#[test]
fn h7_10_a_repeated_cancelled_prompt_appears_once_and_reset_is_ignored() {
    let loaded = source().load(&entry(CANCELLED).location).unwrap();
    let expected = vec![
        user("k-01", "List the files."),
        agent_text("k-02#1", "Listing now."),
        call(
            "tu-9",
            "ls",
            ToolKind::Execute,
            ToolCallStatus::Completed,
            vec![text("README.md\nsrc")],
            vec![],
            Some(json!({"command": "ls"})),
        ),
    ];
    assert_eq!(loaded.transcript.items, expected);
}

#[test]
fn h7_11_changing_only_the_metadata_changes_the_stamp() {
    let dir = tempfile::tempdir().unwrap();
    let sessions_dir = dir.path().join("sessions/cli");
    std::fs::create_dir_all(&sessions_dir).unwrap();
    let log = sessions_dir.join(format!("{MAIN}.jsonl"));
    let json = log.with_extension("json");
    std::fs::copy(log_of(MAIN), &log).unwrap();
    std::fs::copy(log_of(MAIN).with_extension("json"), &json).unwrap();
    let source = KiroSource::with_sessions_dir(sessions_dir.clone());
    let before = source.scan().unwrap()[0].stamp;
    let text = std::fs::read_to_string(&json).unwrap();
    std::fs::write(&json, format!("{text} ")).unwrap();
    let after = source.scan().unwrap()[0].stamp;
    assert_ne!(before, after, "the metadata file is part of the session's stamp");
    assert_eq!(source.locate(&json), Some(SourceLocation::file(log.clone())), "metadata maps to its log");
    assert_eq!(
        source.locate(&sessions_dir.join(format!("{MAIN}.lock"))),
        None,
        "lock files request a rescan"
    );
}

#[test]
fn h7_12_the_model_comes_from_rts_model_state() {
    let cancelled = source().read_meta(&entry(CANCELLED)).unwrap().unwrap();
    assert_eq!(cancelled.models, ["claude-haiku-4.5"]);
    let main = source().read_meta(&entry(MAIN)).unwrap().unwrap();
    assert_eq!(main.model(), Some("claude-sonnet-4.5"));
}
