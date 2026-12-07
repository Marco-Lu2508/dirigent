//! Acceptance tests for CS3: lease claims, the no-double-fire rule and the interrupted sweep.
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::sync::{Arc, Barrier};
use std::time::Duration;

use chrono::{DateTime, TimeZone, Utc};
use chrono_tz::Tz;
use dirigent_sched::AutomationStore;
use dirigent_sched::cron::{next_after, parse};
use rusqlite::{Connection, params};

const ZONE: &str = "Europe/Berlin";
const CRON: &str = "0 9 * * *";

fn at(secs: i64) -> DateTime<Utc> {
    Utc.timestamp_opt(1_800_000_000 + secs, 0).single().expect("valid instant")
}

fn millis(at: DateTime<Utc>) -> i64 {
    at.timestamp_millis()
}

/// A database file in a temporary directory, opened through the store so migrations have run.
struct Fixture {
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
    store: AutomationStore,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("dirigent.db");
    let store = AutomationStore::open(&path).expect("open store");
    Fixture { _dir: dir, path, store }
}

fn raw(path: &std::path::Path) -> Connection {
    let conn = Connection::open(path).expect("open raw");
    conn.pragma_update(None, "foreign_keys", true).expect("pragma");
    conn
}

/// Inserts an automation row with the given next run and enabled flag.
fn insert_automation(path: &std::path::Path, id: &str, cron: Option<&str>, next: Option<i64>, enabled: bool) {
    raw(path)
        .execute(
            "INSERT INTO automations (id, name, prompt, agent_json, cwd, zone, cron, enabled, next_run_utc, \
             last_run_utc, created_at, updated_at) VALUES (?1, 'n', 'p', '{}', '/tmp', ?2, ?3, ?4, ?5, NULL, 0, 0)",
            params![id, ZONE, cron, i64::from(enabled), next],
        )
        .expect("insert automation");
}

fn count_runs(path: &std::path::Path, automation: &str) -> i64 {
    raw(path)
        .query_row("SELECT COUNT(*) FROM sched_runs WHERE automation_id = ?1", [automation], |row| row.get(0))
        .expect("count")
}

fn next_run(path: &std::path::Path, automation: &str) -> Option<i64> {
    raw(path)
        .query_row("SELECT next_run_utc FROM automations WHERE id = ?1", [automation], |row| row.get(0))
        .expect("next_run_utc")
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime")
}

/// Test 1: two enabled automations due at `t` and one disabled: the first claim returns exactly two fires, the
/// second returns none.
#[test]
fn test1_claims_each_due_automation_once() {
    let f = fixture();
    let t = at(0);
    insert_automation(&f.path, "a1", Some(CRON), Some(millis(t)), true);
    insert_automation(&f.path, "a2", Some(CRON), Some(millis(t)), true);
    insert_automation(&f.path, "off", Some(CRON), Some(millis(t)), false);

    let rt = runtime();
    let fires = rt.block_on(f.store.claim_due(t, "a", Duration::from_secs(60))).expect("claim");
    assert_eq!(fires.len(), 2, "exactly the two enabled automations fire");
    let mut ids: Vec<_> = fires.iter().map(|fire| fire.automation_id.clone()).collect();
    ids.sort();
    assert_eq!(ids, vec!["a1".to_owned(), "a2".to_owned()]);
    assert!(fires.iter().all(|fire| fire.fire_at == t), "each fire carries the scheduled instant");

    let again = rt.block_on(f.store.claim_due(t, "a", Duration::from_secs(60))).expect("second claim");
    assert!(again.is_empty(), "a second claim at the same instant returns none");
    assert_eq!(count_runs(&f.path, "off"), 0, "a disabled automation never fires");
}

/// Test 2: two threads claim the same automation at the same instant; exactly one fire is inserted. Repeated 200
/// times with fresh automations so every iteration races on a new unique key.
#[test]
fn test2_racing_owners_insert_one_fire() {
    let f = fixture();
    let t = at(0);
    let path = Arc::new(f.path.clone());
    let store = Arc::new(f.store.clone());

    for iteration in 0..200 {
        let id = format!("race{iteration}");
        insert_automation(&path, &id, Some(CRON), Some(millis(t)), true);

        let barrier = Arc::new(Barrier::new(2));
        let handles: Vec<_> = ["left", "right"]
            .into_iter()
            .map(|owner| {
                let (barrier, store) = (Arc::clone(&barrier), Arc::clone(&store));
                std::thread::spawn(move || {
                    let rt = runtime();
                    barrier.wait();
                    rt.block_on(store.claim_due(t, owner, Duration::from_secs(60))).expect("claim")
                })
            })
            .collect();
        let total: usize = handles.into_iter().map(|h| h.join().expect("thread").len()).sum();

        assert_eq!(total, 1, "iteration {iteration}: exactly one owner wins the claim");
        assert_eq!(count_runs(&path, &id), 1, "iteration {iteration}: exactly one run row");
    }
}

/// Test 3: a run with an expired lease (until `t+60s`) is swept at `t+120s`; a run with a live lease is untouched.
#[test]
fn test3_sweep_marks_only_expired_leases() {
    let f = fixture();
    let t = at(0);
    insert_automation(&f.path, "sw", Some(CRON), None, true);
    let conn = raw(&f.path);
    for (run, fire, until) in [("expired", 0_i64, at(60)), ("live", 1, at(300))] {
        conn.execute(
            "INSERT INTO sched_runs (id, automation_id, fire_at_utc, state, lease_owner, lease_until, started_at) \
             VALUES (?1, 'sw', ?2, 'running', 'a', ?3, ?4)",
            params![run, millis(t) + fire, millis(until), millis(t)],
        )
        .expect("insert run");
    }
    drop(conn);

    let swept = runtime().block_on(f.store.sweep_interrupted(at(120))).expect("sweep");
    assert_eq!(swept, 1, "only the expired run is marked");

    let conn = raw(&f.path);
    let state = |run: &str| -> String {
        conn.query_row("SELECT state FROM sched_runs WHERE id = ?1", [run], |row| row.get(0)).expect("state")
    };
    assert_eq!(state("expired"), "interrupted");
    assert_eq!(state("live"), "running");
}

/// Test 4: after a claim, `next_run_utc` equals `next_after` of the old value, computed by the CS1 cron functions.
#[test]
fn test4_next_run_matches_next_after() {
    let f = fixture();
    let old = Utc.with_ymd_and_hms(2026, 12, 6, 8, 0, 0).single().expect("instant");
    insert_automation(&f.path, "nx", Some(CRON), Some(millis(old)), true);

    let rt = runtime();
    let fires = rt.block_on(f.store.claim_due(old, "a", Duration::from_secs(60))).expect("claim");
    assert_eq!(fires.len(), 1);

    let zone: Tz = ZONE.parse().expect("zone");
    let expected = next_after(&parse(CRON).expect("cron"), old, zone).expect("occurrence");
    assert_eq!(next_run(&f.path, "nx"), Some(millis(expected)));
}

/// Test 2 (schema): the database itself refuses a second run row for the same automation and fire instant, whatever the
/// row id is. The claim's own row id (`<automation>@<fire>`) is a primary key too, so the race test above passes even
/// without the `UNIQUE (automation_id, fire_at_utc)` constraint; this test pins the constraint.
#[test]
fn test2b_unique_automation_and_fire_is_enforced_by_the_schema() {
    let f = fixture();
    insert_automation(&f.path, "dup", Some(CRON), None, true);
    let conn = raw(&f.path);
    let insert = |run: &str| {
        conn.execute(
            "INSERT INTO sched_runs (id, automation_id, fire_at_utc, state, lease_owner, lease_until, started_at) \
             VALUES (?1, 'dup', 1000, 'running', 'a', 2000, 1000)",
            [run],
        )
    };
    insert("first").expect("first row");
    let err =
        insert("second-id-same-fire").expect_err("the same automation and fire instant must be refused");
    assert!(err.to_string().contains("UNIQUE"), "unexpected error: {err}");
    assert_eq!(count_runs(&f.path, "dup"), 1);
}
