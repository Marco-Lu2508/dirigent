//! CAT-13 store tests: migration 0003 on a copy of a P0 database, and CRUD round trips of definitions, state and
//! picks. Real SQLite files in a temporary directory; synthetic data only.

#![allow(clippy::expect_used, clippy::unwrap_used)] // tests may panic on setup failures

use std::collections::BTreeMap;

use dirigent_store::{AgentDefRow, Store};
use dirigent_types::{
    AgentId, AgentSource, AgentSpec, AgentState, ControlValue, InstallMethod, SourcePreference,
};
use rusqlite::Connection;

const P0_SCHEMA: &str = include_str!("../migrations/0001_initial.sql");

fn spec(id: &str) -> AgentSpec {
    serde_json::from_value(serde_json::json!({
        "id": id, "name": "Fixture", "protocol": "acp", "source": "command",
        "links": { "docs": "https://example.invalid/docs" }, "trust": "community",
        "launch": { "program": "/bin/true", "args": ["--acp"] }
    }))
    .expect("spec parses")
}

fn def(id: &str, source: AgentSource) -> AgentDefRow {
    AgentDefRow { id: AgentId::new(id), source, spec: spec(id), created_at_ms: 10, updated_at_ms: 10 }
}

/// Test 1: migration 0003 applies to a P0 database that holds sessions; the old tables and rows stay intact.
#[test]
fn migration_applies_to_a_p0_database_and_keeps_its_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("p0.db");
    {
        let conn = Connection::open(&path).expect("raw");
        conn.execute_batch("CREATE TABLE schema_version (version INTEGER PRIMARY KEY);")
            .expect("bookkeeping");
        conn.execute_batch(P0_SCHEMA).expect("apply 0001");
        conn.execute("INSERT INTO schema_version (version) VALUES (1)", []).expect("record 1");
        for id in ["s1", "s2"] {
            conn.execute(
                "INSERT INTO sessions (id, agent_id, title, cwd, state, state_kind, created_at_ms, updated_at_ms)
                 VALUES (?1, 'agent', 'Title', '/tmp/work', '{}', 'idle', 1000, 1000)",
                [id],
            )
            .expect("insert session");
        }
    }
    let store = Store::open(&path).expect("upgrade");
    assert_eq!(store.list_agent_defs().expect("defs").len(), 0);
    let conn = Connection::open(&path).expect("raw again");
    let version: i64 = conn.query_row("SELECT MAX(version) FROM schema_version", [], |r| r.get(0)).unwrap();
    assert_eq!(version, 12);
    let titles: i64 = conn
        .query_row("SELECT COUNT(*) FROM sessions WHERE title = 'Title' AND cwd = '/tmp/work'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(titles, 2, "both P0 sessions are intact");
    for table in ["settings", "events", "agent_defs", "agent_state"] {
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                [table],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1, "table {table} exists");
    }
}

/// Test 2: definitions, state and picks round-trip; picks and state do not overwrite each other.
#[test]
fn defs_state_and_picks_round_trip() {
    let store = Store::open_in_memory().expect("store");
    let row = def("mine", AgentSource::Command);
    store.put_agent_def(&row).expect("put");
    assert_eq!(store.list_agent_defs().expect("list"), vec![row.clone()]);
    let mut changed = row.clone();
    changed.spec.name = "Renamed".into();
    changed.created_at_ms = 99;
    changed.updated_at_ms = 20;
    store.put_agent_def(&changed).expect("replace");
    let listed = store.list_agent_defs().expect("list");
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (listed[0].spec.name.as_str(), listed[0].created_at_ms, listed[0].updated_at_ms),
        ("Renamed", 10, 20)
    );
    assert!(
        store.put_agent_def(&def("builtin", AgentSource::Builtin)).is_err(),
        "the table refuses built-ins"
    );

    let id = AgentId::new("mine");
    assert_eq!(store.agent_state(&id).expect("none"), None);
    let state = AgentState {
        enabled: false,
        pinned_version: Some("1.2.3".into()),
        hold: true,
        source_preference: SourcePreference::Managed,
        method: Some(InstallMethod::Npm),
        args: Some(vec!["--flag".into()]),
        env: BTreeMap::from([("A".to_owned(), "1".to_owned())]),
        secret_names: vec!["API_KEY".into()],
    };
    store.put_agent_state(&id, &state).expect("put state");
    assert_eq!(store.agent_state(&id).expect("state"), Some(state.clone()));

    let picks = BTreeMap::from([
        ("model".to_owned(), ControlValue::Select("deep-1".into())),
        ("think".to_owned(), ControlValue::Toggle(true)),
    ]);
    store.put_default_picks(&id, &picks).expect("put picks");
    assert_eq!(store.default_picks(&id).expect("picks"), picks);
    assert_eq!(store.agent_state(&id).expect("state"), Some(state.clone()), "picks left the state alone");
    let mut other = state.clone();
    other.hold = false;
    store.put_agent_state(&id, &other).expect("update state");
    assert_eq!(store.default_picks(&id).expect("picks"), picks, "state left the picks alone");

    assert!(store.default_picks(&AgentId::new("nobody")).expect("empty").is_empty());
    store.delete_agent_def(&id).expect("delete");
    assert_eq!(store.list_agent_defs().expect("list").len(), 0);
    assert_eq!(store.agent_state(&id).expect("gone"), None, "the overrides go with the definition");
    store.delete_agent_def(&id).expect("deleting twice is fine");
}
