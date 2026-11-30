//! The Kiro source never panics on foreign data and resolves its store through the environment: edge records,
//! every byte prefix of every fixture, and the registry (docs/plans/P1-history-parsers.md, H7 C4, C5 and C8).
//! The main acceptance tests are in `kiro_source.rs`.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use dirigent_history::sources::kiro::{AGENT_ID, KiroSource};
use dirigent_history::{HistorySource, ScanEntry, SourceEnv, SourceLocation, SourceRegistry};
use dirigent_types::{
    AgentId, MessageId, ToolCall, ToolCallId, ToolCallStatus, ToolContent, ToolKind, TranscriptItem,
};
use support::copy_dir;

const MAIN: &str = "0b9a1c2e-5555-4a5b-8c9d-000000000005";
const CANCELLED: &str = "0b9a1c2e-6666-4a5b-8c9d-000000000006";
const EDGE: &str = "0b9a1c2e-7777-4a5b-8c9d-000000000007";

fn fixtures_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/kiro")
}

fn source() -> KiroSource {
    KiroSource::with_sessions_dir(fixtures_root().join("sessions/cli"))
}

fn agent() -> AgentId {
    AgentId::new(AGENT_ID)
}

fn log_of(id: &str) -> PathBuf {
    fixtures_root().join("sessions/cli").join(format!("{id}.jsonl"))
}

fn entry(id: &str) -> ScanEntry {
    source().scan().unwrap().into_iter().find(|entry| entry.location.path == log_of(id)).unwrap()
}

/// A fresh copy of the Kiro fixtures in a temporary directory; returns the guard and the `.kiro` home.
fn copy_store() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("kiro");
    copy_dir(&fixtures_root(), &home);
    (dir, home)
}

// ---- C4: unknown kinds, unknown and wrongly typed fields, an invalid line and a truncated last record ----

#[test]
fn h7_c4_the_edge_fixture_loads_what_it_can_and_counts_the_rest() {
    let loaded = source().load(&entry(EDGE).location).unwrap();
    assert_eq!(loaded.skipped_lines, 2, "the invalid line and the truncated last record");
    let expected = vec![
        TranscriptItem::UserMessage {
            id: MessageId::new("e-1"),
            text: "Hello edge".into(),
            attachments: Vec::new(),
        },
        TranscriptItem::AgentMessage {
            id: MessageId::new("e-2#1"),
            text: "Answer with bad block before.".into(),
        },
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("tu-x"),
            title: "Tool call".into(),
            kind: ToolKind::Other,
            status: ToolCallStatus::Completed,
            content: vec![ToolContent::Text { text: "orphan".into() }],
            locations: Vec::new(),
            raw_input: None,
        }),
    ];
    assert_eq!(loaded.transcript.items, expected);
}

// ---- C5: every byte prefix of every fixture loads and summarises ----

#[test]
fn h7_c5_every_prefix_of_every_fixture_loads_without_panicking() {
    let dir = tempfile::tempdir().unwrap();
    let sessions = dir.path().join("sessions/cli");
    std::fs::create_dir_all(&sessions).unwrap();
    let source = KiroSource::with_sessions_dir(sessions.clone());
    for id in [MAIN, CANCELLED, EDGE] {
        let log_bytes = std::fs::read(log_of(id)).unwrap();
        let json_bytes = std::fs::read(log_of(id).with_extension("json")).unwrap();
        let log = sessions.join(format!("{id}.jsonl"));
        let json = log.with_extension("json");
        // Truncate the log with the metadata intact, then the metadata with the log intact.
        for cut in 0..=log_bytes.len() {
            std::fs::write(&log, &log_bytes[..cut]).unwrap();
            std::fs::write(&json, &json_bytes).unwrap();
            check_prefix(&source, &log);
        }
        std::fs::write(&log, &log_bytes).unwrap();
        for cut in 0..=json_bytes.len() {
            std::fs::write(&json, &json_bytes[..cut]).unwrap();
            check_prefix(&source, &log);
        }
    }
}

/// Loads and summarises the current state of `log`; any panic or error fails the test.
fn check_prefix(source: &KiroSource, log: &Path) {
    let location = SourceLocation::file(log.to_path_buf());
    let loaded = source.load(&location).unwrap();
    let stamp = loaded.meta.stamp;
    let found = ScanEntry { location, stamp };
    source.read_meta(&found).unwrap();
}

// ---- C8: the registry finds the fixtures through the relocation variable ----

#[test]
fn h7_c8_the_registry_finds_the_fixtures_through_kiro_home() {
    let (guard, home) = copy_store();
    let env =
        SourceEnv::new(Some(guard.path().join("no-home"))).with_var("KIRO_HOME", home.as_os_str().to_owned());
    let registry = SourceRegistry::with_builtin_sources(&env);
    assert!(registry.agent_ids().contains(&agent()));
    let results = registry.refresh_all(&HashMap::new(), 4);
    let (_, kiro) = results.into_iter().find(|(id, _)| *id == agent()).unwrap();
    assert_eq!(kiro.unwrap().changed.len(), 3);
}
