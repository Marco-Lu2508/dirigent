//! CO8 concurrency tests: engage racing engage, engage racing release, engage racing `DelegationService::start`.
//! Real threads (multi-thread runtime), no sleeps; the clock is the fixed one of the fixture.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "support/fake_spawner.rs"]
mod fake_spawner;
#[path = "support/halt_fixture.rs"]
mod halt_fixture;

use std::sync::Arc;

use dirigent_sched::delegation::{ChannelSink, DelegationService, HaltCheck};
use dirigent_sched::error::{DelegationError, OrchError};
use dirigent_sched::halt::Halt;
use dirigent_types::{
    AgentId, AgentRef, AskPolicy, DelegationRequest, SandboxPolicy, SessionId, TaskBudget, TaskState,
};
use fake_spawner::FakeSpawner;
use halt_fixture::{FixedClock, HaltSpawner, World, user};

/// Eight engages at once: one wins, the others return an empty report; every session is stopped exactly once and
/// there is one `halted` audit row.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn engage_racing_engage_is_idempotent() {
    let mut world = World::new();
    for _ in 0..5 {
        world.add_task(TaskState::Running);
    }
    let halt = Arc::new(
        Halt::load(Arc::clone(&world.store), world.spawner.clone(), world.clock.clone()).expect("load"),
    );
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let halt = Arc::clone(&halt);
            tokio::spawn(async move { halt.engage(user()).await.expect("engage") })
        })
        .collect();
    let mut stopped = 0;
    for handle in handles {
        stopped += handle.await.expect("join").stopped.len();
    }
    assert_eq!(stopped, 5);
    assert_eq!(world.spawner.stops().len(), 5);
    assert_eq!(world.audit_count("halted"), 1);
    assert!(halt.is_engaged());
}

/// Engage and release at once, many rounds: whatever the order, the flag, the saved row and the audit log agree.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn engage_racing_release_ends_consistent() {
    let world = World::new();
    let halt = Arc::new(
        Halt::<HaltSpawner, FixedClock>::load(
            Arc::clone(&world.store),
            world.spawner.clone(),
            world.clock.clone(),
        )
        .expect("load"),
    );
    for _ in 0..25 {
        let (a, b) = (Arc::clone(&halt), Arc::clone(&halt));
        let engage = tokio::spawn(async move { a.engage(user()).await.expect("engage") });
        let release = tokio::spawn(async move { b.release(user()).await.expect("release") });
        engage.await.expect("join");
        release.await.expect("join");
        let last = world.audit().last().map(|entry| entry.0.clone());
        let engaged = halt.is_engaged();
        assert_eq!(world.halt_row(), Some(engaged));
        if let Some(last) = last {
            assert_eq!(last, if engaged { "halted" } else { "released" });
        }
        // Back to a known state for the next round.
        halt.release(user()).await.expect("release");
        assert!(!halt.is_engaged());
    }
    assert_eq!(world.audit_count("halted"), world.audit_count("released"));
}

fn request(parent: &SessionId) -> DelegationRequest {
    DelegationRequest {
        parent: parent.clone(),
        target: AgentRef { agent: AgentId::new("agent-a"), profile: None },
        prompt: "do the work".to_owned(),
        budget: TaskBudget::default(),
        ask: AskPolicy::FailClosed,
        sandbox: SandboxPolicy::Off,
    }
}

/// Starts race the engage: each start either refuses with `Halted` (and spawned nothing) or got a child. After the
/// engage returned no start gets through, and the number of spawns equals the number of successful starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn engage_racing_delegation_start_spawns_nothing_after_the_flag() {
    let world = World::new();
    let spawner = FakeSpawner::new(Arc::clone(&world.store));
    let halt =
        Arc::new(Halt::load(Arc::clone(&world.store), spawner.clone(), world.clock.clone()).expect("load"));
    let (sink, _rx) = ChannelSink::new(1024);
    let svc = Arc::new(DelegationService::new(
        Arc::clone(&world.store),
        spawner.clone(),
        Arc::clone(&halt) as Arc<dyn HaltCheck>,
        Arc::new(sink),
        world.clock.clone(),
    ));
    let parent = world.add_session("p");
    let starts: Vec<_> = (0..40)
        .map(|_| {
            let svc = Arc::clone(&svc);
            let parent = parent.clone();
            tokio::spawn(async move { svc.start(request(&parent)).await })
        })
        .collect();
    let engage = {
        let halt = Arc::clone(&halt);
        tokio::spawn(async move { halt.engage(user()).await.expect("engage") })
    };
    engage.await.expect("join");
    assert!(halt.is_engaged());
    let late = svc.start(request(&parent)).await;
    assert_eq!(late.unwrap_err(), OrchError::Delegation(DelegationError::Halted));
    let (mut ok, mut refused) = (0, 0);
    for start in starts {
        match start.await.expect("join") {
            Ok(_) => ok += 1,
            Err(OrchError::Delegation(DelegationError::Halted)) => refused += 1,
            Err(other) => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(ok + refused, 40);
    assert_eq!(spawner.spawns().len(), ok, "a refused start must not spawn");
    assert_eq!(world.audit_count("halted"), 1);
}
