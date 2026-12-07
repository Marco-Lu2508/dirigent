//! Acceptance tests for CS8: heartbeat and goal commands through the Prime driver.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::PathBuf;

use dirigent_drivers::prime::{PrimeAgentConfig, PrimeDriver, goal_text};
use dirigent_drivers::{AgentDriver, DriverError, SessionHandle, StartSession};
use dirigent_fake_prime::{FakePrime, FakePrimeHandle, Scenario};
use dirigent_prime::Endpoint;
use dirigent_sched::SchedError;
use dirigent_sched::heartbeat::commands::{
    GoalAction, HeartbeatDraft, Objective, goal_prompt, pause, resume, set,
};
use dirigent_types::{AgentId, AgentInfo, AgentProtocol, GoalCommand, ScheduleDelivery};
use serde_json::Value;

/// A fake daemon, a Prime driver on it and one running session.
struct Rig {
    fake: FakePrimeHandle,
    _driver: PrimeDriver,
    session: SessionHandle,
    _cwd: tempfile::TempDir,
}

async fn rig() -> Rig {
    let fake = FakePrime::start(Scenario::default());
    let info = AgentInfo {
        id: AgentId::new("prime"),
        name: "Prime Agent".to_owned(),
        protocol: AgentProtocol::Prime,
        available: true,
        description: None,
        runtime: None,
    };
    let endpoint = Endpoint::new(fake.socket.clone(), PathBuf::from("/nonexistent/prime-agent"));
    let driver = PrimeDriver::new(PrimeAgentConfig::new(info, endpoint));
    let cwd = tempfile::tempdir().expect("cwd");
    let session = driver.start_session(StartSession::new(cwd.path())).await.expect("session");
    Rig { fake, _driver: driver, session, _cwd: cwd }
}

/// The commands of one type that the fake received, in arrival order.
fn received(fake: &FakePrimeHandle, ty: &str) -> Vec<Value> {
    fake.received().into_iter().map(|e| e["command"].clone()).filter(|c| c["type"] == ty).collect()
}

fn draft(schedule: &str, prompt: &str, delivery: ScheduleDelivery) -> HeartbeatDraft {
    HeartbeatDraft { schedule: schedule.to_owned(), prompt: prompt.to_owned(), delivery }
}

/// Test 1: `set` sends the three fields to the fake as `heartbeat_set`, and the returned job has an id.
#[tokio::test]
async fn test1_set_records_heartbeat_set_and_returns_job() {
    let rig = rig().await;
    let job = set(&rig.session, draft("*/15 * * * *", "check the build", ScheduleDelivery::Steer))
        .await
        .expect("set");

    let sets = received(&rig.fake, "heartbeat_set");
    assert_eq!(sets.len(), 1, "one heartbeat_set");
    assert_eq!(sets[0]["schedule"], "*/15 * * * *");
    assert_eq!(sets[0]["prompt"], "check the build");
    assert_eq!(sets[0]["deliveryMode"], "steer");
    assert!(!job.id.is_empty(), "the returned job has an id");
}

/// Test 2: a schedule that is not a cron expression is `InvalidCron` and makes no driver call.
#[tokio::test]
async fn test2_invalid_schedule_makes_no_driver_call() {
    let rig = rig().await;
    let err = set(&rig.session, draft("every day", "check the build", ScheduleDelivery::Steer))
        .await
        .expect_err("refused");

    assert!(matches!(err, SchedError::InvalidCron(_)), "got {err:?}");
    assert!(received(&rig.fake, "heartbeat_set").is_empty(), "no heartbeat_set reached the fake");
}

/// Test 3: a prompt of 8,001 characters is a validation error and makes no driver call.
#[tokio::test]
async fn test3_overlong_prompt_makes_no_driver_call() {
    let rig = rig().await;
    let prompt = "x".repeat(8_001);
    let err = set(&rig.session, draft("*/15 * * * *", &prompt, ScheduleDelivery::Steer))
        .await
        .expect_err("refused");

    assert!(matches!(err, SchedError::Driver(DriverError::Rejected(_))), "got {err:?}");
    assert!(received(&rig.fake, "heartbeat_set").is_empty(), "no heartbeat_set reached the fake");
}

/// Test 4 (pure): the goal text is the driver's `/goal` text, and an objective over 2,000 characters is rejected.
#[test]
fn test4_goal_prompt_is_pure_and_bounded() {
    let text =
        goal_prompt(GoalAction::Objective(Objective { text: "ship P3".to_owned(), budget: Some(5000) }));
    assert_eq!(text.expect("valid objective"), "/goal --budget 5000 ship P3");

    let driver_text =
        goal_text(&GoalCommand::Set { objective: "ship P3".to_owned(), token_budget: Some(5000) });
    assert_eq!(driver_text, "/goal --budget 5000 ship P3");

    let long = "y".repeat(2_001);
    let rejected = goal_prompt(GoalAction::Objective(Objective { text: long, budget: None }));
    assert!(matches!(rejected, Err(SchedError::Driver(DriverError::Rejected(_)))));
}

/// Test 5: pause then resume are sent as `heartbeat_update` with the actions `pause` and `resume`.
#[tokio::test]
async fn test5_pause_then_resume_are_recorded_in_order() {
    let rig = rig().await;
    set(&rig.session, draft("*/15 * * * *", "check the build", ScheduleDelivery::Steer)).await.expect("set");
    pause(&rig.session).await.expect("pause");
    resume(&rig.session).await.expect("resume");

    let actions: Vec<Value> =
        received(&rig.fake, "heartbeat_update").iter().map(|c| c["action"].clone()).collect();
    assert_eq!(actions, [Value::from("pause"), Value::from("resume")]);
}
