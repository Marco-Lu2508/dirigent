//! Acceptance tests of the Antigravity source (H18). Every conversation database is built at test time from
//! synthetic steps (`tests/support/antigravity_db.rs`); nothing is read from the real home directory.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use dirigent_history::sources::antigravity::AntigravitySource;
use dirigent_history::{HistorySource, SourceEnv, SourceLocation, SourceRegistry};
use dirigent_types::{ToolCallStatus, TranscriptItem};
use support::antigravity_db::{
    command_step, failed_edit_step, planner_step, user_step, write_conversation, write_model, write_summaries,
};

const CONV: &str = "0b9a1c2e-5555-4a5b-8c9d-000000000005";
const LEGACY: &str = "0b9a1c2e-6666-4a5b-8c9d-000000000006";
const EMPTY: &str = "0b9a1c2e-7777-4a5b-8c9d-000000000007";

/// The five steps of the main conversation.
fn main_steps() -> Vec<Vec<u8>> {
    vec![
        user_step("Fix the failing parser test"),
        planner_step(
            "I will run the tests.",
            "Need to see the output first.",
            &[("call-1", "run_command", "{\"command\":\"cargo test\"}")],
        ),
        command_step("call-1", "cargo test", 0, "test result: ok", 1_790_000_005),
        failed_edit_step("call-2", "/home/dev/demo/src/parser.rs", "edit rejected", 1_790_000_010),
        planner_step("The parser now passes.", "", &[]),
    ]
}

/// A `.gemini` home with a CLI conversation, a legacy conversation and an empty (not yet started) database.
fn fixture() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join(".gemini");
    let cli = home.join("antigravity-cli");
    let cli_conversations = cli.join("conversations");
    fs::create_dir_all(&cli_conversations).unwrap();
    write_conversation(&cli_conversations.join(format!("{CONV}.db")), &main_steps());
    write_model(&cli_conversations.join(format!("{CONV}.db")), 0, "gemini-fixture-flash");
    write_summaries(
        &cli.join("conversation_summaries.db"),
        &[(CONV, "Fixture title", "file:///home/dev/demo")],
    );
    fs::write(cli_conversations.join(format!("{EMPTY}.db")), b"").unwrap();

    let legacy = home.join("antigravity-acp").join("conversations");
    fs::create_dir_all(&legacy).unwrap();
    write_conversation(&legacy.join(format!("{LEGACY}.db")), &[user_step("legacy prompt")]);
    fs::write(
        legacy.join(format!("{LEGACY}.meta")),
        "{\"cwd\": \"/home/dev/legacy\", \"mode_id\": \"default\"}",
    )
    .unwrap();
    (dir, home)
}

fn source(home: &Path) -> AntigravitySource {
    AntigravitySource::with_home_dir(home)
}

fn main_db(home: &Path) -> PathBuf {
    home.join("antigravity-cli/conversations").join(format!("{CONV}.db"))
}

fn entry_for(source: &AntigravitySource, native_id: &str) -> dirigent_history::ScanEntry {
    source
        .scan()
        .unwrap()
        .into_iter()
        .find(|entry| entry.location.path.file_stem().and_then(|s| s.to_str()) == Some(native_id))
        .expect("fixture conversation is listed")
}

/// C1: scan lists exactly the fixture conversations, and a missing store yields an empty list.
#[test]
fn antigravity_c1_scan_lists_the_fixture_conversations() {
    let (_guard, home) = fixture();
    let mut ids: Vec<String> = source(&home)
        .scan()
        .unwrap()
        .iter()
        .map(|entry| entry.location.path.file_stem().unwrap().to_str().unwrap().to_owned())
        .collect();
    ids.sort();
    let mut expected = vec![CONV.to_owned(), LEGACY.to_owned(), EMPTY.to_owned()];
    expected.sort();
    assert_eq!(ids, expected);

    let missing = tempfile::tempdir().unwrap();
    let listed = source(&missing.path().join("none")).scan().unwrap();
    assert!(listed.is_empty(), "a missing store lists nothing, got {listed:?}");
}

/// C1b: a database in a subdirectory of `conversations` is not a conversation and is not listed.
#[test]
fn antigravity_c1b_nested_database_is_not_listed() {
    let (_guard, home) = fixture();
    let nested = home.join("antigravity-cli/conversations/nested");
    fs::create_dir_all(&nested).unwrap();
    write_conversation(&nested.join("0b9a1c2e-8888-4a5b-8c9d-000000000008.db"), &[user_step("nested")]);
    let listed = source(&home).scan().unwrap();
    assert_eq!(listed.len(), 3, "a nested database is not a conversation, got {listed:?}");
}

/// C2: `read_meta` of the main conversation names every field.
#[test]
fn antigravity_c2_read_meta_of_the_main_conversation() {
    let (_guard, home) = fixture();
    let src = source(&home);
    let meta = src.read_meta(&entry_for(&src, CONV)).unwrap().expect("main conversation has messages");
    assert_eq!(meta.key.agent_id.as_str(), "antigravity");
    assert_eq!(meta.key.native_id, CONV);
    assert_eq!(meta.title.as_deref(), Some("Fixture title"));
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/demo"));
    assert_eq!(meta.git_branch, None);
    assert_eq!(meta.models, vec!["gemini-fixture-flash".to_owned()]);
    assert_eq!(meta.created_at_ms, 1_790_000_005_000);
    assert_eq!(meta.updated_at_ms, 1_790_000_010_000);
    // One user prompt and two replies with text; the tool steps are not counted as messages.
    assert_eq!(meta.message_count, 3);
    assert_eq!(meta.parent, None);
    assert_eq!(meta.location, SourceLocation::file(main_db(&home)));
    assert_eq!(meta.stamp.len, 5, "the stamp length is the step count");
}

/// C3: load builds the transcript from the steps, in order, with the tool call and its outcome.
#[test]
fn antigravity_c3_load_builds_the_transcript() {
    let (_guard, home) = fixture();
    let loaded = source(&home).load(&SourceLocation::file(main_db(&home))).unwrap();
    let items = &loaded.transcript.items;
    assert!(
        matches!(&items[0], TranscriptItem::UserMessage { text, .. } if text == "Fix the failing parser test")
    );
    assert!(items.iter().any(
        |item| matches!(item, TranscriptItem::AgentMessage { text, .. } if text == "The parser now passes.")
    ));
    let call = items
        .iter()
        .find_map(|item| match item {
            TranscriptItem::ToolCall(call) if call.id.as_str() == "call-1" => Some(call),
            _ => None,
        })
        .expect("the announced command is in the transcript");
    assert_eq!(call.status, ToolCallStatus::Completed);
    assert_eq!(call.title, "run_command");
    assert_eq!(loaded.skipped_lines, 0);
}

/// C4: an edge conversation with an unknown field, a truncated payload and a non-protobuf payload loads with the
/// readable steps, and the two unreadable payloads are counted in `skipped_lines`.
#[test]
fn antigravity_c4_edge_payloads_are_skipped_not_fatal() {
    let dir = tempfile::tempdir().unwrap();
    let conversations = dir.path().join("antigravity-cli/conversations");
    fs::create_dir_all(&conversations).unwrap();
    let db = conversations.join("edge.db");
    let mut with_unknown = user_step("prompt with an unknown field");
    with_unknown.extend_from_slice(&[0xB8, 0x3E, 0x01]); // field 999, varint 1
    let mut truncated = user_step("truncated");
    truncated.truncate(truncated.len() - 3);
    write_conversation(&db, &[with_unknown, truncated, vec![0xFF, 0xFF, 0xFF]]);
    let loaded = AntigravitySource::with_home_dir(dir.path()).load(&SourceLocation::file(db)).unwrap();
    assert_eq!(loaded.skipped_lines, 2);
    assert!(
        matches!(&loaded.transcript.items[..], [TranscriptItem::UserMessage { text, .. }] if text == "prompt with an unknown field")
    );
}

/// C5: every byte prefix of every fixture step loads and summarises without panicking.
#[test]
fn antigravity_c5_every_prefix_loads_without_panic() {
    let dir = tempfile::tempdir().unwrap();
    let conversations = dir.path().join("antigravity-cli/conversations");
    fs::create_dir_all(&conversations).unwrap();
    for (index, step) in main_steps().iter().enumerate() {
        for len in 0..=step.len() {
            let db = conversations.join(format!("prefix-{index}-{len}.db"));
            write_conversation(&db, std::slice::from_ref(&step[..len].to_vec()));
            let src = AntigravitySource::with_home_dir(dir.path());
            let loaded = src.load(&SourceLocation::file(db.clone())).unwrap();
            let _ = src.read_meta(&ScanEntryFor::new(&db).0).unwrap();
            let _ = loaded;
        }
    }
}

/// C6: the store resolves from `GEMINI_HOME` (tilde expanded) or the `~/.gemini` default.
#[test]
fn antigravity_c6_home_resolves_from_the_environment() {
    let default = AntigravitySource::new(&SourceEnv::new(Some(PathBuf::from("/home/dev"))));
    assert_eq!(default.home_dir(), Some(Path::new("/home/dev/.gemini")));
    let relocated =
        SourceEnv::new(Some(PathBuf::from("/home/dev"))).with_var("GEMINI_HOME", "~/profile/.gemini");
    assert_eq!(AntigravitySource::new(&relocated).home_dir(), Some(Path::new("/home/dev/profile/.gemini")));
    let blank = SourceEnv::new(Some(PathBuf::from("/home/dev"))).with_var("GEMINI_HOME", "");
    assert_eq!(AntigravitySource::new(&blank).home_dir(), Some(Path::new("/home/dev/.gemini")));
}

/// C7: `read_meta` and `load` agree on the summary.
#[test]
fn antigravity_c7_read_meta_and_load_agree() {
    let (_guard, home) = fixture();
    let src = source(&home);
    let from_meta = src.read_meta(&entry_for(&src, CONV)).unwrap().unwrap();
    let from_load = src.load(&SourceLocation::file(main_db(&home))).unwrap().meta;
    assert_eq!(from_meta, from_load);
}

/// C8: the registry finds the fixtures through `GEMINI_HOME`.
#[test]
fn antigravity_c8_registry_finds_the_fixtures_through_the_variable() {
    let (_guard, home) = fixture();
    let env = SourceEnv::new(None).with_var("GEMINI_HOME", home.as_os_str());
    let registry = SourceRegistry::with_builtin_sources(&env);
    let found = registry.agent_ids().iter().any(|id| id.as_str() == "antigravity");
    assert!(found, "antigravity is a builtin source");
    let src = registry.get(&dirigent_types::AgentId::new("antigravity")).expect("registered");
    let entries = src.scan().unwrap();
    assert_eq!(entries.len(), 3, "the registry's source reads the fixture home");
}

/// Test 9: the title and cwd come from the CLI summaries database.
#[test]
fn antigravity_9_title_and_cwd_come_from_the_summaries_database() {
    let (_guard, home) = fixture();
    let src = source(&home);
    let meta = src.read_meta(&entry_for(&src, CONV)).unwrap().unwrap();
    assert_eq!(meta.title.as_deref(), Some("Fixture title"));
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/demo"));
}

/// Test 10: a legacy conversation takes its working directory from the `.meta` sidecar.
#[test]
fn antigravity_10_legacy_sidecar_supplies_the_cwd() {
    let (_guard, home) = fixture();
    let src = source(&home);
    let meta = src.read_meta(&entry_for(&src, LEGACY)).unwrap().unwrap();
    assert_eq!(meta.cwd.as_deref(), Some("/home/dev/legacy"));
}

/// Test 11: a zero-byte database is listed, and reads as an empty conversation rather than an error.
#[test]
fn antigravity_11_empty_file_is_listed_as_empty() {
    let (_guard, home) = fixture();
    let src = source(&home);
    let entry = entry_for(&src, EMPTY);
    assert!(src.read_meta(&entry).unwrap().is_none());
}

/// Test 12: an unknown step field number is ignored and does not count as skipped.
#[test]
fn antigravity_12_unknown_step_field_is_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let conversations = dir.path().join("antigravity-cli/conversations");
    fs::create_dir_all(&conversations).unwrap();
    let db = conversations.join("unknown.db");
    let mut step = user_step("hello");
    step.extend_from_slice(&[0xB8, 0x3E, 0x01]); // field 999, varint 1
    write_conversation(&db, &[step]);
    let loaded = AntigravitySource::with_home_dir(dir.path()).load(&SourceLocation::file(db)).unwrap();
    assert_eq!(loaded.skipped_lines, 0);
    assert_eq!(loaded.transcript.items.len(), 1);
}

/// Helper so C5 can reuse the scan entry shape without a full scan.
struct ScanEntryFor(dirigent_history::ScanEntry);

impl ScanEntryFor {
    fn new(db: &Path) -> Self {
        let stamp = dirigent_history::SourceStamp { len: 0, modified_ms: 0 };
        Self(dirigent_history::ScanEntry { location: SourceLocation::file(db.to_path_buf()), stamp })
    }
}
