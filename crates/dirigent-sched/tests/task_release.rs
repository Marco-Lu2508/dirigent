//! REL1: `TaskService::release` moves a task the global halt stopped from `halted` to `queued`. Refused while the halt
//! is engaged, refused for a session, refused for a task that is not halted; audited as `released` with no prompt.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "support/fake_spawner.rs"]
mod fake_spawner;
#[path = "support/task_world.rs"]
mod task_world;

use std::sync::atomic::Ordering;

use dirigent_sched::error::OrchError;
use dirigent_types::{Actor, SessionId, TaskState};
use task_world::{World, user};

fn session_actor() -> Actor {
    Actor::Session(SessionId::new("s-agent"))
}

/// A task moved to `halted` the way the halt does it (the stored state, no run).
async fn halted_task(world: &World, service: &task_world::Service) -> dirigent_types::TaskId {
    let task = service.create(world.draft("halt me"), user()).await.expect("create");
    world.store.orch().set_task_state(&task, TaskState::Halted).expect("halted");
    task
}

/// A halted task is queued again once the halt is released; the audit row is `released` and carries no prompt.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn release_of_a_halted_task_requeues_it_after_the_halt_is_released() {
    let world = World::new();
    let service = world.service(true);
    let task = service.create(world.draft("halt me"), user()).await.expect("create");
    world.store.orch().set_task_state(&task, TaskState::Halted).expect("halted");
    world.halt.0.store(true, Ordering::SeqCst);
    let refused = service.release(&task, user());
    assert_eq!(refused, Err(OrchError::Halted));
    assert_eq!(world.state(&task), TaskState::Halted, "still halted while the halt is engaged");
    world.halt.0.store(false, Ordering::SeqCst);
    service.release(&task, user()).expect("release");
    assert_eq!(world.state(&task), TaskState::Queued);
    let released: Vec<_> = world.audit().into_iter().filter(|row| row.0 == "released").collect();
    assert_eq!(released.len(), 1, "one released row");
    assert_eq!(released[0].3, task.as_str());
    let text = released[0].4.to_string();
    assert!(!text.contains("write out.txt"), "the audit carries no prompt: {text}");
}

/// A session may not release, and a task that is not halted is refused with `InvalidTransition`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn release_is_user_only_and_needs_a_halted_task() {
    let world = World::new();
    let service = world.service(true);
    let halted = halted_task(&world, &service).await;
    assert_eq!(service.release(&halted, session_actor()), Err(OrchError::Forbidden));
    assert_eq!(world.state(&halted), TaskState::Halted);
    let draft = service.create(world.draft("draft"), user()).await.expect("create");
    let refused = service.release(&draft, user());
    assert!(matches!(refused, Err(OrchError::InvalidTransition { .. })), "{refused:?}");
    assert_eq!(world.state(&draft), TaskState::Draft);
}
