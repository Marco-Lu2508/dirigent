//! Acceptance tests for CS9: personal agent store, timeline and memory files.
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use dirigent_sched::SchedError;
use dirigent_sched::personal::{BrainRef, Kind, MAX_PERSONA_CHARS, NewPersonalAgent, PersonalStore};
use rusqlite::Connection;

/// A store in a temporary data root; the database lives inside that root.
struct Fixture {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
    db: std::path::PathBuf,
    store: PersonalStore,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("data");
    std::fs::create_dir_all(&root).expect("data root");
    let db = root.join("dirigent.db");
    let store = PersonalStore::open(&db, &root).expect("open store");
    Fixture { _dir: dir, root, db, store }
}

fn new_agent(store: &PersonalStore, brain: &str) -> String {
    let agent = store
        .create_agent(&NewPersonalAgent {
            name: "Helper".into(),
            persona: "Calm and brief.".into(),
            rules: "Answer in English.\nNo emojis.".into(),
            brain: BrainRef { agent_id: brain.into(), profile: None },
        })
        .expect("create agent");
    agent.id
}

/// Test 1: `append` assigns seq 1, 2, 3; a second writer inserting seq 2 directly violates `UNIQUE(agent_id, seq)`.
#[test]
fn test1_seq_is_sequential_and_unique_is_enforced() {
    let f = fixture();
    let id = new_agent(&f.store, "agent-a");
    let seqs: Vec<i64> = (0..3)
        .map(|i| f.store.append(&id, Kind::Message, &format!("message {i}")).expect("append").seq)
        .collect();
    assert_eq!(seqs, vec![1, 2, 3]);

    let conn = Connection::open(&f.db).expect("second writer");
    let err = conn
        .execute(
            "INSERT INTO personal_timeline (id, agent_id, seq, kind, body, created_at) VALUES ('dup', ?1, 2, 'message', 'x', 0)",
            [&id],
        )
        .expect_err("duplicate seq must fail");
    let text = err.to_string();
    assert!(text.contains("UNIQUE"), "expected a UNIQUE violation, got: {text}");
}

/// Test 2: changing the brain keeps the timeline and the memory list unchanged.
#[test]
fn test2_brain_switch_keeps_timeline_and_memory() {
    let f = fixture();
    let id = new_agent(&f.store, "agent-a");
    f.store.append(&id, Kind::Message, "hello").expect("append");
    f.store.append(&id, Kind::Summary, "summary").expect("append");
    f.store.write_memory(&id, "remember this").expect("memory");

    let timeline_before = f.store.timeline(&id).expect("timeline");
    let memories_before = f.store.memories(&id).expect("memories").memories;

    f.store
        .set_brain(&id, &BrainRef { agent_id: "agent-b".into(), profile: Some("work".into()) })
        .expect("switch brain");

    let agent = f.store.get_agent(&id).expect("agent");
    assert_eq!(agent.brain.agent_id, "agent-b");
    assert_eq!(f.store.timeline(&id).expect("timeline"), timeline_before);
    assert_eq!(f.store.memories(&id).expect("memories").memories, memories_before);
    assert_eq!(timeline_before.len(), 2);
    assert_eq!(memories_before.len(), 1);
}

/// Test 3: a `memory` directory that is a symlink to a directory outside the root is refused; nothing is written there.
#[cfg(unix)]
#[test]
fn test3_symlinked_memory_dir_is_refused() {
    let f = fixture();
    let id = new_agent(&f.store, "agent-a");
    let outside = tempfile::tempdir().expect("outside dir");
    let agent_dir = f.root.join("personal").join(&id);
    std::fs::create_dir_all(&agent_dir).expect("agent dir");
    std::os::unix::fs::symlink(outside.path(), agent_dir.join("memory")).expect("symlink");

    let err = f.store.write_memory(&id, "secret").expect_err("symlink must be refused");
    assert!(matches!(err, SchedError::UnsafePath(_)), "got {err:?}");
    let written: Vec<_> = std::fs::read_dir(outside.path()).expect("read outside").collect();
    assert!(written.is_empty(), "nothing may be written outside the root");
}

/// Test 4: one invalid UTF-8 memory file is skipped and counted; the valid one is returned.
#[test]
fn test4_invalid_utf8_memory_is_skipped_and_counted() {
    let f = fixture();
    let id = new_agent(&f.store, "agent-a");
    f.store.write_memory(&id, "valid memory").expect("valid memory");
    let dir = f.root.join("personal").join(&id).join("memory");
    std::fs::write(dir.join("mem-00000000000070008000000000000000.md"), [0xFF_u8, 0xFE]).expect("bad file");

    let list = f.store.memories(&id).expect("list");
    assert_eq!(list.memories.len(), 1);
    assert_eq!(list.memories[0].body, "valid memory");
    assert_eq!(list.skipped, 1);
}

/// Test 5: a persona of 4,001 characters is a validation error.
#[test]
fn test5_persona_over_limit_is_rejected() {
    let f = fixture();
    let persona = "p".repeat(MAX_PERSONA_CHARS + 1);
    let err = f
        .store
        .create_agent(&NewPersonalAgent {
            name: "Helper".into(),
            persona,
            rules: String::new(),
            brain: BrainRef { agent_id: "agent-a".into(), profile: None },
        })
        .expect_err("long persona must fail");
    assert!(matches!(err, SchedError::InvalidPersonal(_)), "got {err:?}");
}

/// Test 6: an agent id that is not a safe path component (`../x`) writes nowhere and is refused.
#[test]
fn test6_traversal_id_writes_nowhere() {
    let f = fixture();
    let err = f.store.write_memory("../x", "escape").expect_err("traversal id must fail");
    assert!(matches!(err, SchedError::InvalidPersonal(_)), "got {err:?}");
    assert!(!f.root.join("x").exists());
    assert!(!f.root.parent().expect("parent").join("x").exists());
    assert!(!f.root.join("personal").exists());
}
