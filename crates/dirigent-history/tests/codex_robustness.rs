//! Robustness and edge-case acceptance tests for the Codex source (H2): the edge fixture, every truncation of the
//! fixtures, and the `apply_patch` locations. Fixtures live in `tests/fixtures/codex`.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::{Path, PathBuf};

use dirigent_history::sources::codex::CodexSource;
use dirigent_history::{HistorySource, SessionKey, SourceLocation};
use dirigent_types::{MessageId, StopReason, ToolCall, ToolCallId, ToolCallStatus, ToolKind, TranscriptItem};
use serde_json::json;

const THREAD_EDGE: &str = "0b9a1c2e-c0de-4a5b-8c9d-000000000004";
const EDGE: &str =
    "sessions/2026/03/03/rollout-2026-03-03T08-00-00-0b9a1c2e-c0de-4a5b-8c9d-000000000004.jsonl";
const MAIN: &str =
    "sessions/2026/03/01/rollout-2026-03-01T10-00-00-0b9a1c2e-c0de-4a5b-8c9d-000000000001.jsonl";
const FIXTURE_FILES: [&str; 4] = [
    "sessions/2026/03/01/rollout-2026-03-01T10-00-00-0b9a1c2e-c0de-4a5b-8c9d-000000000001.jsonl",
    "sessions/2026/03/01/rollout-2026-03-01T11-00-00-0b9a1c2e-c0de-4a5b-8c9d-000000000002.jsonl",
    "sessions/2026/03/02/rollout-2026-03-02T09-30-00-0b9a1c2e-c0de-4a5b-8c9d-000000000003_1.jsonl",
    EDGE,
];

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/codex")
}

fn source_at(home: &Path) -> CodexSource {
    CodexSource::with_home(home)
}

#[test]
fn h2_4_the_edge_rollout_loads_what_it_can_and_counts_the_rest() {
    let path = fixtures().join(EDGE);
    let loaded = source_at(&fixtures()).load(&SourceLocation::file(&path)).unwrap();
    // The bad JSON line and the truncated last line are counted; unknown kinds, wrongly typed fields are not.
    assert_eq!(loaded.skipped_lines, 2);
    assert_eq!(loaded.meta.key, SessionKey::new("codex", THREAD_EDGE));
    assert_eq!(loaded.meta.cwd, None, "a numeric cwd is not text");
    assert_eq!(loaded.meta.git_branch, None, "a string git field is not a branch");
    assert_eq!(loaded.meta.message_count, 2);
    let expected = vec![
        TranscriptItem::UserMessage {
            id: MessageId::new("user-4"),
            text: "Edge prompt".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::AgentMessage { id: MessageId::new("agent-5"), text: "Edge reply".into() },
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("c9"),
            title: "shell".into(),
            kind: ToolKind::Execute,
            status: ToolCallStatus::Pending,
            content: Vec::new(),
            locations: Vec::new(),
            raw_input: Some(json!("{broken json")),
        }),
        TranscriptItem::TurnEnded { stop_reason: StopReason::Cancelled },
    ];
    assert_eq!(loaded.transcript.items, expected);
}

#[test]
fn h2_5_every_prefix_of_every_fixture_loads_and_summarises() {
    let dir = tempfile::tempdir().unwrap();
    for rel in FIXTURE_FILES {
        let bytes = std::fs::read(fixtures().join(rel)).unwrap();
        let full = load_bytes(dir.path(), rel, &bytes);
        for cut in (0..bytes.len()).step_by(13) {
            let loaded = load_bytes(dir.path(), rel, &bytes[..cut]);
            assert!(loaded.transcript.items.len() <= full.transcript.items.len(), "{rel} cut {cut}");
            assert!(loaded.meta.message_count <= full.meta.message_count, "{rel} cut {cut}");
        }
    }
}

#[test]
fn h2_13_apply_patch_lists_every_file_it_touches() {
    let dir = tempfile::tempdir().unwrap();
    let body = "{\"type\":\"response_item\",\"payload\":{\"type\":\"custom_tool_call\",\"name\":\"apply_patch\",\"input\":\"*** Begin Patch\\n*** Update File: src/a.rs\\n@@\\n-x\\n+y\\n*** Add File: docs/b.md\\n+hi\\n*** Delete File: old.txt\\n*** End Patch\",\"call_id\":\"p1\"}}\n";
    let loaded = load_bytes(dir.path(), "patch", body.as_bytes());
    let call = loaded.transcript.items.iter().find_map(|item| match item {
        TranscriptItem::ToolCall(call) => Some(call),
        _ => None,
    });
    let paths: Vec<&str> = call.unwrap().locations.iter().map(|loc| loc.path.as_str()).collect();
    assert_eq!(paths, ["src/a.rs", "docs/b.md", "old.txt"]);
}

#[test]
fn h2_15_locate_maps_rollouts_to_themselves_and_reverts_to_a_rescan() {
    let source = source_at(&fixtures());
    let main = fixtures().join(MAIN);
    assert_eq!(source.locate(&main), Some(SourceLocation::file(&main)));
    let reverted = fixtures().join(FIXTURE_FILES[2]);
    assert_eq!(source.locate(&reverted), None, "a reverted rollout can supersede its thread: rescan");
    assert_eq!(source.locate(&fixtures().join("session_index.jsonl")), None);
}

/// Writes `bytes` as a rollout of a fresh Codex home under `root` and loads it.
fn load_bytes(root: &Path, name: &str, bytes: &[u8]) -> dirigent_history::LoadedSession {
    let home = root.join(name.replace('/', "_"));
    let dir = home.join("sessions/2026/03/03");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("rollout-2026-03-03T08-00-00-0b9a1c2e-c0de-4a5b-8c9d-000000000009.jsonl");
    std::fs::write(&file, bytes).unwrap();
    let source = source_at(&home);
    let entry = source.scan().unwrap().into_iter().next().unwrap();
    source.load(&entry.location).unwrap()
}
