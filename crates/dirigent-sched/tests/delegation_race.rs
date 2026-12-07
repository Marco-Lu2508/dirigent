//! CO3 concurrency tests: no task outlives its delegation, stop racing the child's own end gives exactly one terminal
//! state, the sink policy (progress may drop, the summary never), the turn budget and a closed event stream. The
//! clock is injected; the only waiting is polling with a deadline.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "support/env.rs"]
mod env;
#[path = "support/fake_spawner.rs"]
mod fake_spawner;

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use dirigent_sched::delegation::{DelegationOutcome, Published};
use dirigent_sched::spawn::StopReason;
use dirigent_types::{
    Actor, DelegationId, SessionEventKind, SessionState, StopReason as TurnStop, TaskBudget, UserId,
};
use env::Env;

fn turn() -> SessionEventKind {
    SessionEventKind::TurnEnded { stop_reason: TurnStop::EndTurn }
}

fn user() -> Actor {
    Actor::User(UserId::new("u1"))
}

/// Polls until the store row of `id` has ended.
async fn wait_row_ended(env: &Env, id: &DelegationId) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let row = env.store.orch().delegation_row(id).unwrap().expect("row");
        if row.ended_at_ms.is_some() {
            return;
        }
        assert!(Instant::now() < deadline, "the delegation did not end");
        tokio::task::yield_now().await;
    }
}

/// Every way a delegation can end leaves no forwarder task behind (the drop-guard counter returns to zero).
#[tokio::test]
async fn no_forwarder_outlives_its_delegation() {
    let mut env = Env::new();
    let parent = env.add_session("p", "agent-p", None);
    let mut ids = Vec::new();
    for _ in 0..4 {
        ids.push(env.svc.start(Env::request(&parent, "agent-a")).await.expect("start"));
    }
    assert_eq!(env.live.load(Ordering::SeqCst), 4);
    let children = env.spawner.children();
    env.spawner.emit(&children[0], turn()).await;
    env.spawner.emit(&children[0], SessionEventKind::StateChanged(SessionState::Idle)).await;
    env.spawner
        .emit(&children[1], SessionEventKind::StateChanged(SessionState::Failed { reason: "boom".into() }))
        .await;
    env.spawner.close_events(&children[2]);
    env.svc.stop(&ids[3], user()).await.expect("stop");
    let mut outcomes = Vec::new();
    for _ in 0..4 {
        outcomes.push(env.until_summary().await.1.outcome);
    }
    outcomes.sort_by_key(|o| format!("{o:?}"));
    assert_eq!(
        outcomes,
        vec![
            DelegationOutcome::Done,
            DelegationOutcome::Failed,
            DelegationOutcome::Failed,
            DelegationOutcome::Stopped
        ]
    );
    env.wait_no_forwarders().await;
}

/// Dropping the service aborts its forwarders.
#[tokio::test]
async fn dropping_the_service_ends_the_forwarders() {
    let env = Env::new();
    let parent = env.add_session("p", "agent-p", None);
    for _ in 0..3 {
        env.svc.start(Env::request(&parent, "agent-a")).await.expect("start");
    }
    let live = env.live.clone();
    assert_eq!(live.load(Ordering::SeqCst), 3);
    drop(env.svc);
    env_wait(&live).await;
}

async fn env_wait(live: &std::sync::atomic::AtomicUsize) {
    env::wait_zero(live).await;
}

/// `stop` racing the child's own end: exactly one summary, one ended row, one terminal audit entry, every round.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stop_racing_the_childs_end_has_exactly_one_terminal_state() {
    for round in 0..40 {
        let mut env = Env::new();
        let (id, _parent, child) = env.start_basic().await;
        for _ in 0..5 {
            env.spawner.emit(&child, turn()).await;
        }
        let spawner = env.spawner.clone();
        let child2 = child.clone();
        let ender = tokio::spawn(async move {
            spawner.emit_lossy(&child2, turn()).await;
            spawner.emit_lossy(&child2, SessionEventKind::StateChanged(SessionState::Idle)).await;
        });
        let stopped = env.svc.stop(&id, user()).await;
        ender.await.expect("ender task");
        assert!(stopped.is_ok(), "round {round}: {stopped:?}");
        let (_progress, summary) = env.until_summary().await;
        assert!(
            matches!(summary.outcome, DelegationOutcome::Done | DelegationOutcome::Stopped),
            "round {round}"
        );
        env.wait_no_forwarders().await;
        let mut extra = 0;
        while let Ok(item) = env.rx.try_recv() {
            extra += usize::from(matches!(item, Published::Summary(_)));
        }
        assert_eq!(extra, 0, "round {round}: a second summary");
        let terminal = env.audit().iter().filter(|a| matches!(a.0.as_str(), "stopped" | "failed")).count();
        assert!(terminal <= 1, "round {round}: {terminal} terminal audit entries");
        let row = env.store.orch().delegation_row(&id).unwrap().expect("row");
        assert!(row.ended_at_ms.is_some(), "round {round}");
    }
}

/// A second stop after the end is a no-op: no second summary, no second audit entry, no second child stop.
#[tokio::test]
async fn stopping_twice_ends_once() {
    let mut env = Env::new();
    let (id, _parent, _child) = env.start_basic().await;
    env.svc.stop(&id, user()).await.expect("first stop");
    env.svc.stop(&id, user()).await.expect("second stop is a no-op");
    let (_, summary) = env.until_summary().await;
    assert_eq!(summary.outcome, DelegationOutcome::Stopped);
    assert_eq!(env.spawner.stops().len(), 1);
    assert!(env.rx.try_recv().is_err());
    assert_eq!(env.audit().iter().filter(|a| a.0 == "stopped").count(), 1);
    env.wait_no_forwarders().await;
}

/// Sink policy: with a full sink the progress events are dropped, the summary is not.
#[tokio::test]
async fn a_full_sink_drops_progress_but_never_the_summary() {
    let mut env = Env::with_sink(1);
    let (id, _parent, child) = env.start_basic().await;
    for _ in 0..10 {
        env.spawner.emit(&child, turn()).await;
    }
    env.spawner.emit(&child, SessionEventKind::StateChanged(SessionState::Idle)).await;
    wait_row_ended(&env, &id).await;
    let first = env.next().await;
    assert!(matches!(first, Published::Progress(..)), "the one slot holds the first progress event");
    let Published::Summary(summary) = env.next().await else { panic!("the summary follows at once") };
    assert_eq!((summary.outcome, summary.turns), (DelegationOutcome::Done, 10));
    env.wait_no_forwarders().await;
    assert!(env.rx.try_recv().is_err(), "the other twelve progress events were dropped");
}

/// A turn over the budget stops the child with `StopReason::Budget` and ends the delegation as `budget_exceeded`.
#[tokio::test]
async fn the_turn_budget_stops_the_child() {
    let mut env = Env::new();
    let parent = env.add_session("p", "agent-p", None);
    let mut req = Env::request(&parent, "agent-a");
    req.budget = TaskBudget { max_turns: 1, ..TaskBudget::default() };
    let id = env.svc.start(req).await.expect("start");
    let child = env.spawner.children().pop().expect("child");
    env.spawner.emit(&child, turn()).await;
    env.spawner.emit(&child, turn()).await;
    let (_, summary) = env.until_summary().await;
    assert_eq!((summary.outcome, summary.turns), (DelegationOutcome::BudgetExceeded, 2));
    assert_eq!(env.spawner.stops(), vec![(child, StopReason::Budget)]);
    assert!(env.audit().iter().any(|a| a.0 == "budget_exceeded" && a.3 == id.as_str()));
    env.wait_no_forwarders().await;
}

/// A closed event stream before the child finished is a failure, not a hang.
#[tokio::test]
async fn a_closed_event_stream_fails_the_delegation() {
    let mut env = Env::new();
    let (id, _parent, child) = env.start_basic().await;
    env.spawner.close_events(&child);
    let (_, summary) = env.until_summary().await;
    assert_eq!(summary.outcome, DelegationOutcome::Failed);
    let row = env.store.orch().delegation_row(&id).unwrap().expect("row");
    assert!(matches!(row.state, SessionState::Failed { .. }));
    env.wait_no_forwarders().await;
}

/// `progress` is live while the delegation runs and answers from the store afterwards.
#[tokio::test]
async fn progress_reads_live_then_from_the_store() {
    let mut env = Env::new();
    let (id, _parent, child) = env.start_basic().await;
    env.spawner.emit(&child, turn()).await;
    let _ = env.next().await;
    assert_eq!(env.svc.progress(&id).await.expect("live").turns, 1);
    env.svc.stop(&id, user()).await.expect("stop");
    assert_eq!(env.svc.progress(&id).await.expect("stored").status, SessionState::Closed);
    assert!(env.svc.progress(&DelegationId::new("nope")).await.is_err());
}
