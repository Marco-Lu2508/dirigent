//! Acceptance tests for CS6: keyset-paginated run history and the page limit rules.
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::path::Path;

use dirigent_sched::AutomationStore;
use dirigent_sched::history::{LIMIT_DEFAULT, list_runs};
use rusqlite::{Connection, params};

const AUTOMATION: &str = "auto-1";
const BASE_MS: i64 = 1_800_000_000_000;
const HOUR_MS: i64 = 3_600_000;

struct Fixture {
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
    store: AutomationStore,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("dirigent.db");
    let store = AutomationStore::open(&path).expect("open store");
    let fixture = Fixture { _dir: dir, path, store };
    insert_automation(&fixture.path, AUTOMATION);
    fixture
}

fn raw(path: &Path) -> Connection {
    let conn = Connection::open(path).expect("open raw");
    conn.pragma_update(None, "foreign_keys", true).expect("pragma");
    conn
}

fn insert_automation(path: &Path, id: &str) {
    raw(path)
        .execute(
            "INSERT INTO automations (id, name, prompt, agent_json, cwd, zone, cron, enabled, next_run_utc, \
             last_run_utc, created_at, updated_at) VALUES (?1, 'n', 'p', '{}', '/tmp', 'Europe/Berlin', NULL, 1, \
             NULL, NULL, 0, 0)",
            params![id],
        )
        .expect("insert automation");
}

/// Inserts a run row for `hour` hours after the base instant.
fn insert_run(path: &Path, hour: i64) {
    let fire = BASE_MS + hour * HOUR_MS;
    raw(path)
        .execute(
            "INSERT INTO sched_runs (id, automation_id, fire_at_utc, state, lease_owner, lease_until, started_at, \
             finished_at, error) VALUES (?1, ?2, ?3, 'succeeded', 'owner', ?3, ?3, ?3, NULL)",
            params![format!("{AUTOMATION}@{fire}"), AUTOMATION, fire],
        )
        .expect("insert run");
}

/// Test 1: ten runs, `limit 4`: three pages; a run inserted at the top between page 1 and page 2 neither repeats
/// nor skips a row.
#[test]
fn test1_keyset_pages_are_stable_under_insert() {
    let f = fixture();
    for hour in 0..10 {
        insert_run(&f.path, hour);
    }

    let first = list_runs(&f.store, AUTOMATION, None, 4).expect("page 1");
    assert_eq!(first.items.len(), 4);
    let hours: Vec<i64> =
        first.items.iter().map(|r| (r.fire_at.timestamp_millis() - BASE_MS) / HOUR_MS).collect();
    assert_eq!(hours, [9, 8, 7, 6]);

    // A newer run arrives while the caller holds the cursor of page 1.
    insert_run(&f.path, 10);

    let second = list_runs(&f.store, AUTOMATION, first.next_cursor, 4).expect("page 2");
    let hours: Vec<i64> =
        second.items.iter().map(|r| (r.fire_at.timestamp_millis() - BASE_MS) / HOUR_MS).collect();
    assert_eq!(hours, [5, 4, 3, 2]);

    let third = list_runs(&f.store, AUTOMATION, second.next_cursor, 4).expect("page 3");
    let hours: Vec<i64> =
        third.items.iter().map(|r| (r.fire_at.timestamp_millis() - BASE_MS) / HOUR_MS).collect();
    assert_eq!(hours, [1, 0]);
    assert!(third.next_cursor.is_none());
}

/// Test 3: `limit 0` and `limit 101` are rejected with a validation error; the default is 20.
#[test]
fn test3_limit_outside_range_is_rejected() {
    let f = fixture();
    insert_run(&f.path, 0);

    assert!(list_runs(&f.store, AUTOMATION, None, 0).is_err());
    assert!(list_runs(&f.store, AUTOMATION, None, 101).is_err());
    assert!(list_runs(&f.store, AUTOMATION, None, 100).is_ok());
    assert_eq!(LIMIT_DEFAULT, 20);
}

/// Runs of other automations are not listed.
#[test]
fn runs_are_scoped_to_their_automation() {
    let f = fixture();
    insert_automation(&f.path, "auto-2");
    insert_run(&f.path, 0);
    raw(&f.path)
        .execute(
            "INSERT INTO sched_runs (id, automation_id, fire_at_utc, state, lease_owner, lease_until, started_at) \
             VALUES ('x', 'auto-2', ?1, 'running', 'o', 0, 0)",
            params![BASE_MS + HOUR_MS],
        )
        .expect("insert other run");

    let page = list_runs(&f.store, AUTOMATION, None, 20).expect("page");
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].automation_id, AUTOMATION);
    assert!(page.next_cursor.is_none());
}
