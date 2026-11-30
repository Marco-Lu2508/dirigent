//! Acceptance tests for the Codex source (docs/plans/P1-history-parsers.md, task H2) against the synthetic fixtures
//! in `tests/fixtures/codex`.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use dirigent_history::sources::codex::{AGENT_ID, CodexSource};
use dirigent_history::{
    HistorySource, KnownStamps, ScanEntry, SessionKey, SourceEnv, SourceLocation, SourceRegistry, TokenUsage,
};
use dirigent_types::{
    AgentId, MessageId, PlanEntry, PlanEntryPriority, PlanEntryStatus, ToolCall, ToolCallId, ToolCallStatus,
    ToolContent, ToolKind, ToolLocation, TranscriptItem,
};
use serde_json::json;
use support::ms;

const S1: &str = "0b9a1c2e-c0de-4a5b-8c9d-000000000001";
const S3: &str = "0b9a1c2e-c0de-4a5b-8c9d-000000000003";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/codex")
}

fn source() -> CodexSource {
    CodexSource::with_home(fixtures())
}

/// The path of a fixture rollout, relative to the Codex home.
fn rollout(relative: &str) -> PathBuf {
    fixtures().join(relative)
}

const MAIN: &str =
    "sessions/2026/03/01/rollout-2026-03-01T10-00-00-0b9a1c2e-c0de-4a5b-8c9d-000000000001.jsonl";
const SECOND: &str =
    "sessions/2026/03/01/rollout-2026-03-01T11-00-00-0b9a1c2e-c0de-4a5b-8c9d-000000000002.jsonl";
const REVERTED: &str =
    "sessions/2026/03/02/rollout-2026-03-02T09-30-00-0b9a1c2e-c0de-4a5b-8c9d-000000000003_1.jsonl";
const EDGE: &str =
    "sessions/2026/03/03/rollout-2026-03-03T08-00-00-0b9a1c2e-c0de-4a5b-8c9d-000000000004.jsonl";

fn entry_for(path: &Path) -> ScanEntry {
    source().scan().unwrap().into_iter().find(|entry| entry.location.path == path).unwrap()
}

fn text(s: &str) -> Vec<ToolContent> {
    vec![ToolContent::Text { text: s.to_owned() }]
}

#[test]
fn h2_1_scan_lists_the_newest_rollout_per_thread() {
    let entries = source().scan().unwrap();
    let found: Vec<PathBuf> = entries.iter().map(|entry| entry.location.path.clone()).collect();
    let expected: Vec<PathBuf> = [MAIN, SECOND, REVERTED, EDGE].iter().map(|rel| rollout(rel)).collect();
    assert_eq!(found, expected, "notes, the session index and the older reverted rollout are not sessions");
    for entry in &entries {
        let metadata = std::fs::metadata(&entry.location.path).unwrap();
        assert_eq!(entry.stamp.len, metadata.len());
        assert!(entry.location.entry.is_none());
    }
}

#[test]
fn h2_2_summary_of_the_main_session() {
    let item = entry_for(&rollout(MAIN));
    let meta = source().read_meta(&item).unwrap().unwrap();
    assert_eq!(meta.key, SessionKey::new(AGENT_ID, S1));
    assert_eq!(meta.title.as_deref(), Some("Fix README typo"), "the session index name wins");
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/demo"));
    assert_eq!(meta.git_branch.as_deref(), Some("main"));
    assert_eq!(meta.models, ["gpt-5-codex"]);
    assert_eq!(meta.created_at_ms, ms("2026-03-01T10:00:00Z"));
    assert_eq!(meta.updated_at_ms, ms("2026-03-01T10:01:03Z"));
    assert_eq!(meta.message_count, 4);
    let usage =
        TokenUsage { input_tokens: 400, output_tokens: 90, cache_read_tokens: 1100, cache_write_tokens: 0 };
    assert_eq!(meta.usage, usage);
    assert_eq!(meta.parent, None);
    assert_eq!(meta.location, SourceLocation::file(rollout(MAIN)));
    assert_eq!(meta.stamp, item.stamp);
}

#[test]
fn h2_3_transcript_of_the_main_session() {
    let loaded = source().load(&entry_for(&rollout(MAIN)).location).unwrap();
    assert_eq!(loaded.skipped_lines, 0);
    let items = loaded.transcript.items;
    let expected = vec![
        TranscriptItem::UserMessage {
            id: MessageId::new("user-3"),
            text: "List the files and fix the typo in README.md".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::Thought {
            id: MessageId::new("reasoning-5"),
            text: "I should list the directory first. Then open the README.".into(),
        },
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("call_01"),
            title: "ls -la".into(),
            kind: ToolKind::Execute,
            status: ToolCallStatus::Completed,
            content: text("README.md\nsrc\n"),
            locations: Vec::new(),
            raw_input: Some(json!({"command": ["bash", "-lc", "ls -la"], "workdir": "/home/dev/demo"})),
        }),
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("call_02"),
            title: "apply_patch".into(),
            kind: ToolKind::Edit,
            status: ToolCallStatus::Completed,
            content: text(PATCH),
            locations: vec![ToolLocation { path: "README.md".into(), line: None }],
            raw_input: Some(json!(PATCH)),
        }),
        TranscriptItem::Plan {
            entries: vec![
                PlanEntry {
                    content: "List files".into(),
                    priority: PlanEntryPriority::Medium,
                    status: PlanEntryStatus::Completed,
                },
                PlanEntry {
                    content: "Fix typo".into(),
                    priority: PlanEntryPriority::Medium,
                    status: PlanEntryStatus::InProgress,
                },
            ],
        },
        TranscriptItem::AgentMessage {
            id: MessageId::new("agent-13"),
            text: "I listed the files and fixed the typo in README.md.".into(),
        },
        TranscriptItem::UserMessage {
            id: MessageId::new("user-15"),
            text: "Now show the git status".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("call_04"),
            title: "git status --short".into(),
            kind: ToolKind::Execute,
            status: ToolCallStatus::Completed,
            content: text(" M README.md\n"),
            locations: Vec::new(),
            raw_input: Some(json!({"cmd": "git status --short", "workdir": "/home/dev/demo"})),
        }),
        TranscriptItem::AgentMessage {
            id: MessageId::new("agent-18"),
            text: "README.md is modified.".into(),
        },
    ];
    assert_eq!(items, expected);
}

/// The patch the fixture's `apply_patch` call carries (the input string of its custom tool call).
const PATCH: &str =
    "*** Begin Patch\n*** Update File: README.md\n@@\n-Hllo world\n+Hello world\n*** End Patch";

#[test]
fn h2_6_a_store_without_sessions_is_empty_and_the_home_follows_codex_home() {
    let env = SourceEnv::new(Some(PathBuf::from("/home/u")));
    assert_eq!(
        CodexSource::new(&env).watch_roots(),
        vec![PathBuf::from("/home/u/.codex/sessions"), PathBuf::from("/home/u/.codex/session_index.jsonl")]
    );
    let env = env.with_var("CODEX_HOME", "~/alt");
    assert_eq!(CodexSource::new(&env).watch_roots()[0], PathBuf::from("/home/u/alt/sessions"));
    let nowhere = CodexSource::new(&SourceEnv::new(None));
    let found = nowhere.scan().unwrap();
    assert!(found.is_empty(), "{found:?}");
    let roots = nowhere.watch_roots();
    assert!(roots.is_empty(), "{roots:?}");
    let empty = CodexSource::with_home(std::env::temp_dir().join("dirigent-h2-no-such-home"));
    let missing = empty.scan().unwrap();
    assert!(missing.is_empty(), "{missing:?}");
}

#[test]
fn h2_7_read_meta_and_load_agree_on_every_fixture() {
    for rel in [MAIN, SECOND, REVERTED, EDGE] {
        let item = entry_for(&rollout(rel));
        let summary = source().read_meta(&item).unwrap().unwrap();
        let loaded = source().load(&item.location).unwrap();
        assert_eq!(summary, loaded.meta, "{rel}");
    }
}

#[test]
fn h2_9_only_the_newest_rollout_of_a_reverted_thread_is_listed() {
    let entries = source().scan().unwrap();
    let thread_3: Vec<_> =
        entries.iter().filter(|entry| entry.location.path.to_string_lossy().contains(S3)).collect();
    assert_eq!(thread_3.len(), 1, "{thread_3:?}");
    assert_eq!(thread_3[0].location.path, rollout(REVERTED));
    let loaded = source().load(&thread_3[0].location).unwrap();
    assert_eq!(loaded.transcript.items.len(), 2);
    assert_eq!(loaded.meta.key, SessionKey::new(AGENT_ID, S3));
}

#[test]
fn h2_10_the_session_index_name_wins_and_a_blank_one_is_ignored() {
    let named = source().read_meta(&entry_for(&rollout(MAIN))).unwrap().unwrap();
    assert_eq!(named.title.as_deref(), Some("Fix README typo"));
    let blank = source().read_meta(&entry_for(&rollout(SECOND))).unwrap().unwrap();
    assert_eq!(blank.title.as_deref(), Some("Explain the build script"), "falls back to the first prompt");
    let unnamed = source().read_meta(&entry_for(&rollout(REVERTED))).unwrap().unwrap();
    assert_eq!(unnamed.title.as_deref(), Some("Hello from the reverted branch"));
}

#[test]
fn h2_11_no_message_appears_twice_in_the_main_session() {
    let items = source().load(&entry_for(&rollout(MAIN)).location).unwrap().transcript.items;
    let mut ids: Vec<&str> = items
        .iter()
        .filter_map(|item| match item {
            TranscriptItem::UserMessage { id, .. } | TranscriptItem::AgentMessage { id, .. } => {
                Some(id.as_str())
            }
            _ => None,
        })
        .collect();
    let count = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), count);
    assert_eq!(count, 4);
}

#[test]
fn h2_12_usage_is_the_last_cumulative_count_with_cache_split_out() {
    let meta = source().read_meta(&entry_for(&rollout(MAIN))).unwrap().unwrap();
    assert_eq!(meta.usage.total(), 400 + 90 + 1100);
    let loaded = source().load(&entry_for(&rollout(MAIN)).location).unwrap();
    assert_eq!(loaded.meta.usage, meta.usage);
}

#[test]
fn h2_14_an_older_file_without_event_messages_keeps_its_prompts_and_replies() {
    let items = source().load(&entry_for(&rollout(SECOND)).location).unwrap().transcript.items;
    let expected = vec![
        TranscriptItem::UserMessage {
            id: MessageId::new("user-4"),
            text: "Explain the build script".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::AgentMessage {
            id: MessageId::new("agent-6"),
            text: "The build script compiles the Rust crates.".into(),
        },
        TranscriptItem::UserMessage {
            id: MessageId::new("user-7"),
            text: "Thanks, which crate is first?".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::AgentMessage {
            id: MessageId::new("agent-8"),
            text: "dirigent-types comes first.".into(),
        },
    ];
    assert_eq!(items, expected, "the injected environment context is not a prompt");
}

#[test]
fn h2_8_the_builtin_registry_finds_the_fixtures_through_codex_home() {
    let env = SourceEnv::new(Some(PathBuf::from("/nonexistent-home"))).with_var("CODEX_HOME", fixtures());
    let registry = SourceRegistry::with_builtin_sources(&env);
    let agent = AgentId::new(AGENT_ID);
    assert!(registry.agent_ids().contains(&agent));
    let diff = registry.refresh(&agent, &KnownStamps::new()).unwrap();
    assert_eq!(diff.changed.len(), 4);
    assert!(diff.failed.is_empty(), "{:?}", diff.failed);
    let by_path: HashMap<PathBuf, _> =
        diff.changed.iter().map(|meta| (meta.location.path.clone(), meta.key.clone())).collect();
    assert_eq!(by_path.get(&rollout(MAIN)), Some(&SessionKey::new(AGENT_ID, S1)));
}
