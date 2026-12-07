//! Acceptance tests for CS5: tick, fire and finish through a scripted driver, with an injected clock.
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

#[path = "support/fake_driver.rs"]
mod fake_driver;

use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, TimeZone, Utc};
use chrono_tz::Tz;
use dirigent_drivers::AgentDriver;
use dirigent_sched::AutomationStore;
use dirigent_sched::cron::{next_after, parse};
use dirigent_sched::runner::{RunOutcome, RunTask, Scheduler};
use dirigent_types::RunState;
use fake_driver::{FakeDriver, SESSION_ID, Script};
use rusqlite::{Connection, params};

const ZONE: &str = "Europe/Berlin";
const CRON: &str = "0 9 * * *";
const LEASE: Duration = Duration::from_secs(60);
const DEADLINE: Duration = Duration::from_secs(5);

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
fn insert_automation(path: &std::path::Path, id: &str, next: Option<i64>, enabled: bool) {
    raw(path)
        .execute(
            "INSERT INTO automations (id, name, prompt, agent_json, cwd, zone, cron, enabled, next_run_utc, \
             last_run_utc, created_at, updated_at) VALUES (?1, 'n', 'say hello', '{}', '/tmp', ?2, ?3, ?4, ?5, NULL, 0, 0)",
            params![id, ZONE, CRON, i64::from(enabled), next],
        )
        .expect("insert automation");
}

fn next_run(path: &std::path::Path, automation: &str) -> Option<i64> {
    raw(path)
        .query_row("SELECT next_run_utc FROM automations WHERE id = ?1", [automation], |row| row.get(0))
        .expect("next_run_utc")
}

/// State and error text of one run row.
fn run_row(path: &std::path::Path, run: &str) -> (String, Option<String>) {
    raw(path)
        .query_row("SELECT state, error FROM sched_runs WHERE id = ?1", [run], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .expect("run row")
}

fn scheduler(f: &Fixture, driver: &Arc<FakeDriver>) -> Scheduler {
    let drivers: Vec<Arc<dyn AgentDriver>> = vec![driver.clone()];
    Scheduler::new(f.store.clone(), drivers, "test-owner", LEASE)
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime")
}

/// Waits for a run task to finish and returns its outcome.
fn finish(rt: &tokio::runtime::Runtime, task: RunTask) -> RunOutcome {
    rt.block_on(task.handle).expect("join").expect("execute")
}

/// Polls the run row until it leaves `running`, with a deadline. Async, so the runtime drives the fire task.
fn wait_not_running(rt: &tokio::runtime::Runtime, path: &std::path::Path, run: &str) -> String {
    rt.block_on(async {
        let until = Instant::now() + DEADLINE;
        loop {
            let (state, _) = run_row(path, run);
            if state != "running" || Instant::now() >= until {
                return state;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
}

/// Waits until the driver has been asked to start a session, with a deadline; async for the same reason.
fn wait_started(rt: &tokio::runtime::Runtime, driver: &FakeDriver) {
    rt.block_on(async {
        let until = Instant::now() + DEADLINE;
        while driver.starts() == 0 && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
}

/// Test 1: an automation due at `t` gives one `succeeded` run that reports a session id.
#[test]
fn test1_due_automation_succeeds_with_session_id() {
    let f = fixture();
    let t = at(0);
    insert_automation(&f.path, "a1", Some(millis(t)), true);
    let driver = FakeDriver::new(Script::Reply);
    let sched = scheduler(&f, &driver);

    let rt = runtime();
    let report = rt.block_on(sched.tick(t));
    assert!(report.errors.is_empty(), "no store errors: {:?}", report.errors);
    assert_eq!(report.runs.len(), 1, "one fire for one due automation");
    let task = report.runs.into_iter().next().expect("one run");
    let run_id = task.run_id.clone();
    let outcome = finish(&rt, task);

    assert_eq!(outcome.state, RunState::Succeeded);
    assert_eq!(outcome.session_id.as_deref(), Some(SESSION_ID));
    assert_eq!(outcome.error, None);
    assert_eq!(run_row(&f.path, &run_id).0, "succeeded");
    assert_eq!(driver.starts(), 1, "the prompt started one conversation");
}

/// Test 2: a scripted failure gives a `failed` run with the error text, and `next_run_utc` still advances.
#[test]
fn test2_failed_turn_records_error_and_advances_next_run() {
    let f = fixture();
    let t = at(0);
    insert_automation(&f.path, "a2", Some(millis(t)), true);
    let driver = FakeDriver::new(Script::Fail("scripted failure".to_owned()));
    let sched = scheduler(&f, &driver);

    let rt = runtime();
    let report = rt.block_on(sched.tick(t));
    let task = report.runs.into_iter().next().expect("one run");
    let run_id = task.run_id.clone();
    let outcome = finish(&rt, task);

    assert_eq!(outcome.state, RunState::Failed);
    assert_eq!(outcome.error.as_deref(), Some("scripted failure"));
    let (state, error) = run_row(&f.path, &run_id);
    assert_eq!(state, "failed");
    assert_eq!(error.as_deref(), Some("scripted failure"));

    let zone: Tz = ZONE.parse().expect("zone");
    let expected = next_after(&parse(CRON).expect("cron"), t, zone).expect("occurrence");
    assert_eq!(next_run(&f.path, "a2"), Some(millis(expected)), "next_run_utc advanced despite the failure");
}

/// Test 3: the process stops during a run. The lease expires, the restart sweep marks the run `interrupted`, and the
/// driver was called exactly once in total (no replay).
#[test]
fn test3_interrupted_run_is_not_replayed() {
    let f = fixture();
    let t = at(0);
    insert_automation(&f.path, "a3", Some(millis(t)), true);
    let driver = FakeDriver::new(Script::Hang);
    let sched = scheduler(&f, &driver);

    let rt = runtime();
    let report = rt.block_on(sched.tick(t));
    let task = report.runs.into_iter().next().expect("one run");
    let run_id = task.run_id.clone();

    wait_started(&rt, &driver);
    assert_eq!(driver.starts(), 1, "the run reached the driver before the stop");
    task.handle.abort();

    let (state, _) = run_row(&f.path, &run_id);
    assert_eq!(state, "running", "the stopped run is left running until its lease ends");

    // A tick while the lease (60 s) is still live must leave the run alone: only an expired lease is swept.
    let early = rt.block_on(sched.tick(at(30)));
    assert_eq!(early.swept, 0, "a live lease is not swept");
    assert_eq!(run_row(&f.path, &run_id).0, "running", "the run with a live lease stays running");

    let restart = rt.block_on(sched.tick(at(120)));
    assert_eq!(restart.swept, 1, "the expired lease is swept");
    assert_eq!(restart.errors, Vec::<String>::new());
    assert!(restart.runs.is_empty(), "the next fire is in the future, nothing is claimed");
    assert_eq!(run_row(&f.path, &run_id).0, "interrupted");
    assert_eq!(driver.starts(), 1, "the driver was called exactly once in total");
}

/// Test 4: `run_now` on a disabled automation runs it once and leaves `next_run_utc` alone.
#[test]
fn test4_run_now_on_disabled_automation_keeps_next_run() {
    let f = fixture();
    let next = at(3_600);
    insert_automation(&f.path, "off", Some(millis(next)), false);
    let driver = FakeDriver::new(Script::Reply);
    let sched = scheduler(&f, &driver);

    let rt = runtime();
    let run_id = rt.block_on(sched.run_now("off")).expect("run_now");
    assert_eq!(wait_not_running(&rt, &f.path, &run_id), "succeeded");

    assert_eq!(driver.starts(), 1, "the on-demand run started one conversation");
    assert_eq!(next_run(&f.path, "off"), Some(millis(next)), "next_run_utc is unchanged");
}

/// Test 4b: `run_now` for an id that does not exist is refused without a run row.
#[test]
fn test4b_run_now_unknown_automation_is_not_found() {
    let f = fixture();
    let driver = FakeDriver::new(Script::Reply);
    let sched = scheduler(&f, &driver);

    let err = runtime().block_on(sched.run_now("missing")).expect_err("unknown id");
    assert!(matches!(err, dirigent_sched::SchedError::NotFound(_)), "got {err:?}");
    assert_eq!(driver.starts(), 0);
}
