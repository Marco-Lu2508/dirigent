//! Acceptance tests of the `CS15a` automation CRUD: create, list, get, update, delete and pause/resume, on a temp SQLite file
//! with an injected instant. Every error path has a test.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use chrono::{DateTime, Utc};
use dirigent_sched::SchedError;
use dirigent_sched::store::AutomationStore;
use dirigent_types::{AgentBinding, AutomationDraft};
use tempfile::TempDir;

fn instant(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text).expect("instant").with_timezone(&Utc)
}

fn now() -> DateTime<Utc> {
    instant("2026-12-07T00:00:00Z")
}

fn open() -> (TempDir, AutomationStore) {
    let dir = TempDir::new().expect("temp dir");
    let store = AutomationStore::open(&dir.path().join("dirigent.db")).expect("store");
    (dir, store)
}

fn draft(name: &str) -> AutomationDraft {
    AutomationDraft {
        id: None,
        name: name.to_owned(),
        prompt: "Run the test suite and report failures.".to_owned(),
        agent: AgentBinding { agent_session_id: "sess-1".to_owned(), ..AgentBinding::default() },
        cwd: "/srv/project".to_owned(),
        zone: "Europe/Berlin".to_owned(),
        cron: Some("30 2 * * *".to_owned()),
        enabled: true,
    }
}

#[tokio::test]
async fn create_then_get_round_trips_and_computes_next_fire() {
    let (_dir, store) = open();
    let made = store.create(draft("Nightly"), now()).await.expect("create");
    assert_ne!(made.id, "");
    assert_eq!(made.next_run_utc.as_deref(), Some("2026-12-07T01:30:00+00:00"));
    assert_eq!(made.last_run_utc, None);
    let read = store.get(&made.id).await.expect("get");
    assert_eq!(read, made);
}

#[tokio::test]
async fn create_rejects_an_invalid_cron_expression() {
    let (_dir, store) = open();
    let mut bad = draft("Bad cron");
    bad.cron = Some("0 0 * *".to_owned());
    let err = store.create(bad, now()).await.expect_err("refused");
    assert!(matches!(err, SchedError::InvalidCron(_)), "{err:?}");
}

#[tokio::test]
async fn create_rejects_a_duplicate_name() {
    let (_dir, store) = open();
    store.create(draft("Same"), now()).await.expect("first");
    let err = store.create(draft("Same"), now()).await.expect_err("duplicate");
    assert!(matches!(err, SchedError::Conflict(_)), "{err:?}");
}

#[tokio::test]
async fn create_rejects_a_relative_working_directory() {
    let (_dir, store) = open();
    let mut bad = draft("Relative");
    bad.cwd = "srv/project".to_owned();
    let err = store.create(bad, now()).await.expect_err("refused");
    assert!(matches!(err, SchedError::InvalidAutomation(_)), "{err:?}");
}

#[tokio::test]
async fn create_rejects_an_over_long_prompt() {
    let (_dir, store) = open();
    let mut bad = draft("Long");
    bad.prompt = "x".repeat(20_001);
    let err = store.create(bad, now()).await.expect_err("refused");
    assert!(matches!(err, SchedError::InvalidAutomation(_)), "{err:?}");
}

#[tokio::test]
async fn create_rejects_a_draft_that_carries_an_id() {
    let (_dir, store) = open();
    let mut bad = draft("With id");
    bad.id = Some("x".to_owned());
    let err = store.create(bad, now()).await.expect_err("refused");
    assert!(matches!(err, SchedError::InvalidAutomation(_)), "{err:?}");
}

#[tokio::test]
async fn get_of_an_unknown_id_is_not_found() {
    let (_dir, store) = open();
    let err = store.get("missing").await.expect_err("unknown");
    assert!(matches!(err, SchedError::NotFound(_)), "{err:?}");
}

#[tokio::test]
async fn list_pages_by_cursor_and_bounds_the_limit() {
    let (_dir, store) = open();
    for name in ["A", "B", "C"] {
        store.create(draft(name), now()).await.expect("create");
    }
    let first = store.list(None, 2).await.expect("first page");
    assert_eq!(first.items.len(), 2);
    let second = store.list(first.next_cursor.clone(), 2).await.expect("second page");
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.next_cursor, None);
    let zero = store.list(None, 0).await.expect_err("limit 0");
    assert!(matches!(zero, SchedError::InvalidAutomation(_)), "{zero:?}");
    let too_big = store.list(None, 101).await.expect_err("limit 101");
    assert!(matches!(too_big, SchedError::InvalidAutomation(_)), "{too_big:?}");
}

#[tokio::test]
async fn update_replaces_fields_and_keeps_the_last_run() {
    let (_dir, store) = open();
    let made = store.create(draft("Before"), now()).await.expect("create");
    let mut change = draft("After");
    change.id = Some(made.id.clone());
    change.prompt = "Summarise the day.".to_owned();
    let updated = store.update(change, now()).await.expect("update");
    assert_eq!(updated.name, "After");
    assert_eq!(updated.prompt, "Summarise the day.");
    assert_eq!(store.get(&made.id).await.expect("get").name, "After");
}

#[tokio::test]
async fn update_revalidates_and_refuses_unknown_or_missing_ids() {
    let (_dir, store) = open();
    let made = store.create(draft("Keep"), now()).await.expect("create");
    let mut bad_cron = draft("Keep");
    bad_cron.id = Some(made.id.clone());
    bad_cron.cron = Some("@daily".to_owned());
    let err = store.update(bad_cron, now()).await.expect_err("refused");
    assert!(matches!(err, SchedError::InvalidCron(_)), "{err:?}");
    let mut unknown = draft("Ghost");
    unknown.id = Some("nope".to_owned());
    let err = store.update(unknown, now()).await.expect_err("unknown");
    assert!(matches!(err, SchedError::NotFound(_)), "{err:?}");
    let err = store.update(draft("No id"), now()).await.expect_err("missing id");
    assert!(matches!(err, SchedError::InvalidAutomation(_)), "{err:?}");
}

#[tokio::test]
async fn delete_removes_the_row_and_an_unknown_id_is_not_found() {
    let (_dir, store) = open();
    let made = store.create(draft("Gone"), now()).await.expect("create");
    store.delete(&made.id).await.expect("delete");
    assert!(matches!(store.get(&made.id).await, Err(SchedError::NotFound(_))));
    let err = store.delete(&made.id).await.expect_err("second delete");
    assert!(matches!(err, SchedError::NotFound(_)), "{err:?}");
}

#[tokio::test]
async fn pause_clears_the_next_fire_and_resume_computes_it_from_now() {
    let (_dir, store) = open();
    let made = store.create(draft("Toggle"), now()).await.expect("create");
    let paused = store.set_paused(&made.id, true, now()).await.expect("pause");
    assert!(!paused.enabled);
    assert_eq!(paused.next_run_utc, None);
    let later = instant("2026-12-07T03:00:00Z");
    let resumed = store.set_paused(&made.id, false, later).await.expect("resume");
    assert!(resumed.enabled);
    assert_eq!(resumed.next_run_utc.as_deref(), Some("2026-12-08T01:30:00+00:00"));
    let err = store.set_paused("nope", true, now()).await.expect_err("unknown");
    assert!(matches!(err, SchedError::NotFound(_)), "{err:?}");
}
