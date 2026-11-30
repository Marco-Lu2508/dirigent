//! Acceptance tests for the project and script store (CV-10): registration, updates, removal cascades, script rules
//! and the read path. Real SQLite files in a temporary directory; no network, no agents.

#![allow(clippy::expect_used, clippy::unwrap_used)] // tests may panic on setup failures

use std::path::Path;

use dirigent_store::projects::{NewProject, ProjectPatch};
use dirigent_store::scripts::ScriptDraft;
use dirigent_store::{Store, StoreError};
use dirigent_types::{AgentId, ProjectId, ScriptKind};
use rusqlite::{Connection, params};

fn raw(path: &Path) -> Connection {
    let conn = Connection::open(path).expect("open raw connection");
    conn.pragma_update(None, "foreign_keys", true).expect("enable foreign keys");
    conn
}

fn new_project(path: &str, sort_order: i64) -> NewProject {
    NewProject {
        path: path.to_owned(),
        name: format!("name of {path}"),
        color: None,
        default_agent: None,
        sort_order,
    }
}

fn draft(kind: ScriptKind, name: &str, sort_order: i64) -> ScriptDraft {
    ScriptDraft { id: None, kind, name: name.to_owned(), command: format!("echo {name}"), sort_order }
}

fn open() -> (tempfile::TempDir, std::path::PathBuf, Store) {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("dirigent.db");
    let store = Store::open(&path).expect("open store");
    (dir, path, store)
}

fn is_conflict(err: &StoreError) -> bool {
    matches!(err, StoreError::Conflict(_))
}

// Test 1: add, get, duplicate path gives Conflict, list ordering.
#[test]
fn add_get_and_duplicate_path() -> Result<(), StoreError> {
    let (_dir, _path, store) = open();
    let added = store.add_project(&new_project("/work/a", 0), 10)?;
    let fetched = store.get_project(&added.id)?.expect("project exists");
    assert_eq!(fetched.path, "/work/a");
    assert_eq!(fetched.created_at_ms, 10);
    assert_eq!(fetched.scripts, Vec::new());

    let dup = store.add_project(&new_project("/work/a", 5), 20).expect_err("duplicate path");
    assert!(is_conflict(&dup), "{dup:?}");
    Ok(())
}

#[test]
fn list_orders_by_sort_order_then_creation() -> Result<(), StoreError> {
    let (_dir, _path, store) = open();
    let late = store.add_project(&new_project("/work/late", 2), 1)?;
    let second = store.add_project(&new_project("/work/second", 1), 3)?;
    let first = store.add_project(&new_project("/work/first", 1), 2)?;
    let order: Vec<ProjectId> = store.list_projects()?.into_iter().map(|p| p.id).collect();
    assert_eq!(order, vec![first.id, second.id, late.id]);
    Ok(())
}

// Test 2: update semantics.
#[test]
fn update_keeps_clears_and_moves() -> Result<(), StoreError> {
    let (_dir, _path, store) = open();
    let mut new = new_project("/work/u", 0);
    new.color = Some("#112233".to_owned());
    new.default_agent = Some(AgentId::new("claude-code"));
    let added = store.add_project(&new, 1)?;

    let renamed = store.update_project(
        &added.id,
        &ProjectPatch { name: Some("Renamed".into()), ..Default::default() },
        2,
    )?;
    assert_eq!(renamed.name, "Renamed");
    assert_eq!(renamed.color.as_deref(), Some("#112233"), "absent colour is kept");
    assert_eq!(renamed.default_agent, Some(AgentId::new("claude-code")), "absent agent is kept");

    let cleared = store.update_project(
        &added.id,
        &ProjectPatch { color: Some(None), default_agent: Some(None), ..Default::default() },
        3,
    )?;
    assert_eq!(cleared.color, None);
    assert_eq!(cleared.default_agent, None);

    store.add_project(&new_project("/work/other", 1), 4)?;
    let moved =
        store.update_project(&added.id, &ProjectPatch { sort_order: Some(9), ..Default::default() }, 5)?;
    assert_eq!(moved.sort_order, 9);
    let order: Vec<ProjectId> = store.list_projects()?.into_iter().map(|p| p.id).collect();
    assert_eq!(order.last(), Some(&added.id), "the moved project is listed last");

    let missing =
        store.update_project(&ProjectId::new("nope"), &ProjectPatch::default(), 6).expect_err("missing");
    assert!(matches!(missing, StoreError::NotFound(_)), "{missing:?}");
    Ok(())
}

// Test 3: remove cascades to scripts and clears sessions.project_id.
#[test]
fn remove_cascades_and_clears_session_link() -> Result<(), StoreError> {
    let (_dir, path, store) = open();
    let project = store.add_project(&new_project("/work/r", 0), 1)?;
    store.save_script(&project.id, &draft(ScriptKind::Run, "dev", 0))?;
    {
        let conn = raw(&path);
        conn.execute(
            "INSERT INTO sessions (id, agent_id, title, cwd, state, state_kind, created_at_ms, updated_at_ms, project_id)
             VALUES ('s1', 'agent', 'T', '/work/r', '{}', 'idle', 1, 1, ?1)",
            [project.id.as_str()],
        )
        .expect("insert session");
    }
    store.remove_project(&project.id)?;
    assert!(store.get_project(&project.id)?.is_none());
    let conn = raw(&path);
    let scripts: i64 =
        conn.query_row("SELECT COUNT(*) FROM project_scripts", [], |r| r.get(0)).expect("count");
    assert_eq!(scripts, 0);
    let linked: Option<String> = conn
        .query_row("SELECT project_id FROM sessions WHERE id = 's1'", [], |r| r.get(0))
        .expect("session row survives");
    assert_eq!(linked, None);
    assert!(matches!(store.remove_project(&project.id), Err(StoreError::NotFound(_))));
    Ok(())
}

// Test 4: script rules and read path.
#[test]
fn script_rules_order_and_runs() -> Result<(), StoreError> {
    let (_dir, _path, store) = open();
    let project = store.add_project(&new_project("/work/s", 0), 1)?;
    let pid = &project.id;

    let with_run = store.save_script(pid, &draft(ScriptKind::Run, "test", 1))?;
    assert_eq!(with_run.scripts.len(), 1);
    let setup = store.save_script(pid, &draft(ScriptKind::Setup, "install", 5))?;
    let setup_id = setup.scripts[0].id.clone();

    let second_setup =
        store.save_script(pid, &draft(ScriptKind::Setup, "other", 0)).expect_err("second setup");
    assert!(is_conflict(&second_setup), "{second_setup:?}");

    let dup_name = store.save_script(pid, &draft(ScriptKind::Run, "test", 2)).expect_err("duplicate name");
    assert!(is_conflict(&dup_name), "{dup_name:?}");

    store.save_script(pid, &draft(ScriptKind::Run, "lint", 1))?;
    store.save_script(pid, &draft(ScriptKind::Run, "build", 1))?;
    let listed = store.get_project(pid)?.expect("project").scripts;
    let names: Vec<&str> = listed.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["install", "build", "lint", "test"], "setup first, then sort_order, then name");

    store.record_script_run(&setup_id, 3, 100)?;
    let shown = store.get_project(pid)?.expect("project").scripts;
    assert_eq!(shown[0].last_exit_code, Some(3));
    let (owner, fetched) = store.get_script(&setup_id)?.expect("script exists");
    assert_eq!(&owner, pid);
    assert_eq!(fetched.name, "install");

    let test_id = listed.iter().find(|s| s.name == "test").expect("test script").id.clone();
    store.delete_script(&test_id)?;
    let remaining = store.get_project(pid)?.expect("project").scripts;
    assert_eq!(remaining.len(), 3, "deleting one script keeps the others");
    assert!(store.get_script(&test_id)?.is_none());
    Ok(())
}

// Test 5: an unknown stored kind is a read error, not a panic. The CHECK is bypassed on purpose for the fixture.
#[test]
fn unknown_stored_kind_is_an_error() -> Result<(), StoreError> {
    let (_dir, path, store) = open();
    let project = store.add_project(&new_project("/work/k", 0), 1)?;
    {
        let conn = raw(&path);
        conn.pragma_update(None, "ignore_check_constraints", true).expect("bypass CHECK for fixture");
        conn.execute(
            "INSERT INTO project_scripts (id, project_id, kind, name, command) VALUES ('x', ?1, 'other', 'odd', 'true')",
            params![project.id.as_str()],
        )
        .expect("insert unknown kind");
    }
    let listed = store.list_projects();
    assert!(listed.is_err(), "list must fail on unknown kind, got {listed:?}");
    assert!(store.get_project(&project.id).is_err());
    Ok(())
}

// Test 6 (broken-implementation check): removing the setup-uniqueness check must make test 4 fail. Done by hand.
