//! Acceptance tests of `CS15a` beyond CRUD: the cron preview, the bounded personal agent list and the `Scheduler` facade
//! (start, stop awaited, `run_now` on an unknown id).
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use dirigent_sched::SchedError;
use dirigent_sched::cron::{PREVIEW_MAX, preview};
use dirigent_sched::personal::{BrainRef, NewPersonalAgent, PersonalStore};
use dirigent_sched::scheduler::{Scheduler, WallClock};
use tempfile::TempDir;

fn instant(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text).expect("instant").with_timezone(&Utc)
}

struct FixedClock(DateTime<Utc>);

impl WallClock for FixedClock {
    fn now(&self) -> DateTime<Utc> {
        self.0
    }
}

#[test]
fn preview_returns_the_next_local_0230_instants() {
    let from = instant("2026-12-07T00:00:00Z");
    let got = preview("30 2 * * *", "Europe/Berlin", from, 5).expect("preview");
    let expected: Vec<DateTime<Utc>> = [
        "2026-12-07T01:30:00Z",
        "2026-12-08T01:30:00Z",
        "2026-12-09T01:30:00Z",
        "2026-12-10T01:30:00Z",
        "2026-12-11T01:30:00Z",
    ]
    .iter()
    .map(|text| instant(text))
    .collect();
    assert_eq!(got, expected);
}

#[test]
fn preview_refuses_a_bad_expression_zone_or_count() {
    let from = instant("2026-12-07T00:00:00Z");
    assert!(matches!(preview("0 0 * *", "Europe/Berlin", from, 5), Err(SchedError::InvalidCron(_))));
    assert!(matches!(preview("30 2 * * *", "CET", from, 5), Err(SchedError::InvalidZone(_))));
    assert!(matches!(preview("30 2 * * *", "Europe/Berlin", from, 0), Err(SchedError::InvalidAutomation(_))));
    let too_many = PREVIEW_MAX + 1;
    assert!(matches!(
        preview("30 2 * * *", "Europe/Berlin", from, too_many),
        Err(SchedError::InvalidAutomation(_))
    ));
}

#[test]
fn list_agents_is_bounded_and_refuses_an_out_of_range_limit() {
    let dir = TempDir::new().expect("temp dir");
    let db = dir.path().join("dirigent.db");
    let store = PersonalStore::open(&db, dir.path()).expect("personal store");
    for name in ["Ops", "Notes"] {
        store
            .create_agent(&NewPersonalAgent {
                name: name.to_owned(),
                persona: "Calm and brief.".to_owned(),
                rules: "No deploys.".to_owned(),
                brain: BrainRef { agent_id: "kiro".to_owned(), profile: None },
            })
            .expect("create");
    }
    assert_eq!(store.list_agents(1).expect("one").len(), 1);
    assert_eq!(store.list_agents(10).expect("all").len(), 2);
    assert!(matches!(store.list_agents(0), Err(SchedError::InvalidPersonal(_))));
    assert!(matches!(store.list_agents(101), Err(SchedError::InvalidPersonal(_))));
}

#[tokio::test]
async fn scheduler_start_then_stop_awaits_the_loop() {
    let dir = TempDir::new().expect("temp dir");
    let clock = Arc::new(FixedClock(instant("2026-12-07T00:00:00Z")));
    let scheduler =
        Scheduler::new(&dir.path().join("dirigent.db"), clock, Vec::new(), "test", Duration::from_secs(30))
            .expect("scheduler");
    scheduler.start();
    scheduler.start();
    tokio::time::timeout(Duration::from_secs(5), scheduler.stop()).await.expect("stop returns");
    tokio::time::timeout(Duration::from_secs(5), scheduler.stop()).await.expect("second stop returns");
}

#[tokio::test]
async fn scheduler_crud_uses_the_injected_clock() {
    let dir = TempDir::new().expect("temp dir");
    let clock = Arc::new(FixedClock(instant("2026-12-07T00:00:00Z")));
    let scheduler =
        Scheduler::new(&dir.path().join("dirigent.db"), clock, Vec::new(), "test", Duration::from_secs(30))
            .expect("scheduler");
    let draft = dirigent_types::AutomationDraft {
        id: None,
        name: "Facade".to_owned(),
        prompt: "Check the build.".to_owned(),
        agent: dirigent_types::AgentBinding::default(),
        cwd: "/srv/project".to_owned(),
        zone: "Europe/Berlin".to_owned(),
        cron: Some("30 2 * * *".to_owned()),
        enabled: true,
    };
    let made = scheduler.create(draft).await.expect("create");
    assert_eq!(made.next_run_utc.as_deref(), Some("2026-12-07T01:30:00+00:00"));
    let err = scheduler.run_now("missing").await.expect_err("unknown");
    assert!(matches!(err, SchedError::NotFound(_)), "{err:?}");
}
