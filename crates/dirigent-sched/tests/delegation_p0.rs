//! P0 automation fixes for delegations (audit 09, F12/F14/F15): budget enforcement (runtime, cost, turns)
//! server-side, the `FailClosed` ask gate, and the restart reconciliation including a working stop.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "support/env.rs"]
mod env;
#[path = "support/fake_spawner.rs"]
mod fake_spawner;

use std::sync::Arc;
use std::time::{Duration, Instant};

use dirigent_sched::delegation::{DelegationOutcome, DelegationService, HaltCheck};
use dirigent_sched::spawn::StopReason;
use dirigent_types::{
    Actor, ContextUsage, QuestionId, QuestionKind, QuestionRequest, SessionEventKind, SessionState,
    StopReason as TurnStop, TaskBudget, TranscriptItem, UsageCost, UserId,
};
use env::Env;
use fake_spawner::FakeSpawner;

fn turn_ended() -> SessionEventKind {
    SessionEventKind::TurnEnded { stop_reason: TurnStop::EndTurn }
}

fn idle() -> SessionEventKind {
    SessionEventKind::StateChanged(SessionState::Idle)
}

fn usage_cost(micro: i64) -> SessionEventKind {
    SessionEventKind::UsageUpdated(ContextUsage {
        used: 0,
        size: 0,
        cost: Some(UsageCost { amount_micros: micro, currency: "USD".to_owned() }),
        last_turn: None,
    })
}

fn user() -> Actor {
    Actor::User(UserId::new("u1"))
}

async fn start_with_budget(
    env: &Env,
    budget: TaskBudget,
) -> (dirigent_types::DelegationId, dirigent_types::SessionId) {
    let parent = env.add_session("p", "agent-p", None);
    let mut req = Env::request(&parent, "agent-a");
    req.budget = budget;
    let id = env.svc.start(req).await.expect("start");
    let child = env.spawner.children().pop().expect("a child exists");
    (id, child)
}

/// Waits until the fake spawner recorded an answer for `question`, then returns what it recorded.
async fn wait_answered(env: &Env, child: &dirigent_types::SessionId, question: &QuestionId) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if env.spawner.answers().iter().any(|(session, id)| session == child && id == question) {
            return;
        }
        assert!(Instant::now() < deadline, "the question was never answered");
        tokio::task::yield_now().await;
    }
}

/// P0-4: a reported cumulative cost above the limit stops the child (budget outcome, session stopped).
#[tokio::test]
async fn cost_over_limit_stops_the_child() {
    let mut env = Env::new();
    let (_id, child) = start_with_budget(
        &env,
        TaskBudget { max_runtime_secs: 1800, max_turns: 40, max_cost_micro: Some(1000) },
    )
    .await;
    env.spawner.emit(&child, usage_cost(1500)).await;
    let (_before, summary) = env.until_summary().await;
    assert_eq!(summary.outcome, DelegationOutcome::BudgetExceeded);
    assert!(
        env.spawner.stops().contains(&(child.clone(), StopReason::Budget)),
        "stops: {:?}",
        env.spawner.stops()
    );
    env.wait_no_forwarders().await;
}

/// P0-4: a reported cost at (not over) the limit does not stop anything — the limit is a ceiling.
#[tokio::test]
async fn cost_at_limit_lets_the_child_finish() {
    let mut env = Env::new();
    let (_id, child) = start_with_budget(
        &env,
        TaskBudget { max_runtime_secs: 1800, max_turns: 40, max_cost_micro: Some(1000) },
    )
    .await;
    env.spawner.emit(&child, usage_cost(1000)).await;
    env.spawner.emit(&child, turn_ended()).await;
    env.spawner.emit(&child, idle()).await;
    let (_before, summary) = env.until_summary().await;
    assert_eq!(summary.outcome, DelegationOutcome::Done);
    assert!(env.spawner.stops().is_empty(), "nothing was stopped: {:?}", env.spawner.stops());
}

/// P0-4: the runtime budget ends a delegation whose turn never finishes (wall-clock timer), and stops the child.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn runtime_limit_stops_a_never_ending_turn() {
    let mut env = Env::new();
    let (_id, child) =
        start_with_budget(&env, TaskBudget { max_runtime_secs: 1, max_turns: 40, max_cost_micro: None })
            .await;
    // No event ever arrives; the one-second timer must end it.
    let (_before, summary) = env.until_summary().await;
    assert_eq!(summary.outcome, DelegationOutcome::BudgetExceeded);
    assert!(env.spawner.stops().contains(&(child.clone(), StopReason::Budget)));
    env.wait_no_forwarders().await;
}

/// P0-4: the runtime budget is also checked against the service clock at each turn end.
#[tokio::test]
async fn runtime_limit_is_checked_at_turn_end() {
    let mut env = Env::new();
    let (_id, child) =
        start_with_budget(&env, TaskBudget { max_runtime_secs: 60, max_turns: 40, max_cost_micro: None })
            .await;
    env.clock.advance_ms(61_000);
    env.spawner.emit(&child, turn_ended()).await;
    let (_before, summary) = env.until_summary().await;
    assert_eq!(summary.outcome, DelegationOutcome::BudgetExceeded);
    assert!(env.spawner.stops().contains(&(child.clone(), StopReason::Budget)));
}

/// P0-4 (ask gate): under `FailClosed` a child question is answered declined at once through the spawner,
/// instead of hanging until a driver dialog timeout.
#[tokio::test]
async fn fail_closed_question_is_answered_declined() {
    let env = Env::new();
    let (_id, _parent, child) = env.start_basic().await;
    let question = QuestionRequest {
        id: QuestionId::new("q1"),
        message: "which one?".to_owned(),
        kind: QuestionKind::Text,
        resolution: None,
    };
    env.spawner.emit(&child, SessionEventKind::ItemAdded(TranscriptItem::Question(question))).await;
    wait_answered(&env, &child, &QuestionId::new("q1")).await;
}

/// Builds a second service over the same store/spawner, as a restarted server would. The parts are passed
/// in cloned because dropping the first service partially moves `Env` and whole-`Env` borrows stop working.
fn restarted_service(
    store: Arc<dirigent_store::Store>,
    spawner: FakeSpawner,
    halt: Arc<env::FakeHalt>,
    clock: env::FakeClock,
) -> (
    DelegationService<FakeSpawner, env::FakeClock>,
    tokio::sync::mpsc::Receiver<dirigent_sched::delegation::Published>,
) {
    let (sink, rx) = dirigent_sched::delegation::ChannelSink::new(64);
    let svc = DelegationService::new(store, spawner, halt as Arc<dyn HaltCheck>, Arc::new(sink), clock);
    (svc, rx)
}

/// P0-5: after a restart, a delegation row left `running` is reconciled — row ended as interrupted, child
/// session stopped, one summary published. Nothing stays `running` forever.
#[tokio::test]
async fn restart_reconcile_ends_row_and_stops_child() {
    let env = Env::new();
    let (id, _parent, child) = env.start_basic().await;
    let (store, spawner, halt, clock) =
        (Arc::clone(&env.store), env.spawner.clone(), Arc::clone(&env.halt), env.clock.clone());
    let path = env.path.clone();
    drop(env.svc);
    let (svc2, mut rx) = restarted_service(store, spawner, halt, clock);

    let reconciled = svc2.reconcile().await.expect("reconcile");
    assert_eq!(reconciled.len(), 1);
    assert_eq!(reconciled[0].id, id);
    assert_eq!(reconciled[0].child, Some(child.clone()));
    let row = env.store.orch().delegation_row(&id).unwrap().expect("row");
    assert!(row.ended_at_ms.is_some(), "the row ended at reconciliation");
    assert!(matches!(row.state, SessionState::Failed { .. }), "state: {:?}", row.state);
    assert!(
        env.spawner.stops().contains(&(child.clone(), StopReason::Halt)),
        "the child was stopped: {:?}",
        env.spawner.stops()
    );
    let summary = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("summary within deadline")
        .expect("sink open");
    match summary {
        dirigent_sched::delegation::Published::Summary(summary) => {
            assert_eq!(summary.outcome, DelegationOutcome::Failed);
            assert_eq!(summary.delegation, id);
        }
        other @ dirigent_sched::delegation::Published::Progress(..) => {
            panic!("expected the summary, got {other:?}")
        }
    }
    let conn = rusqlite::Connection::open(&path).expect("raw connection");
    let interrupted: i64 = conn
        .query_row("SELECT COUNT(*) FROM orch_audit WHERE action = 'interrupted'", [], |row| row.get(0))
        .expect("count");
    assert_eq!(interrupted, 1, "reconciliation is audited");
}

/// P0-5: `stop` after a restart actually works on a row no registry entry knows any more: it stops the
/// recorded child and ends the row instead of answering `Ok` over a still-running delegation.
#[tokio::test]
async fn stop_after_restart_ends_the_orphan() {
    let env = Env::new();
    let (id, _parent, child) = env.start_basic().await;
    let (store, spawner, halt, clock) =
        (Arc::clone(&env.store), env.spawner.clone(), Arc::clone(&env.halt), env.clock.clone());
    drop(env.svc);
    let (svc2, _rx) = restarted_service(store, spawner, halt, clock);

    svc2.stop(&id, user()).await.expect("stop of the orphan");
    let row = env.store.orch().delegation_row(&id).unwrap().expect("row");
    assert!(row.ended_at_ms.is_some(), "the orphan row ended");
    assert!(
        env.spawner.stops().contains(&(child.clone(), StopReason::User)),
        "the child was stopped: {:?}",
        env.spawner.stops()
    );
    // And stopping the now-ended delegation again is a harmless no-op.
    svc2.stop(&id, user()).await.expect("second stop is a no-op");
}
