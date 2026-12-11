//! Acceptance tests of the kill switch (CO8), numbered as in the section, plus the bounded fan-out and the timeout.
//! The mutation test 8 of the section (skip the task update in `halt.rs`) was not run: fast mode skips mutations.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "support/halt_fixture.rs"]
mod halt_fixture;

use std::sync::Arc;
use std::time::{Duration, Instant};

use dirigent_sched::error::OrchError;
use dirigent_sched::halt::{Halt, STOP_CONCURRENCY};
use dirigent_sched::spawn::StopReason;
use dirigent_sched::tasks::state::{TaskEvent, transition};
use dirigent_types::{Actor, OrchEvent, SessionId, TaskState};
use halt_fixture::{FixedClock, HaltSpawner, World, user};

fn halt_of(world: &World) -> Halt<HaltSpawner, FixedClock> {
    Halt::load(Arc::clone(&world.store), world.spawner.clone(), world.clock.clone()).expect("load")
}

/// 1: 50 running sessions are stopped, all with `StopReason::Halt`, within 2 s, with one `halted` audit row; the
/// fan-out is concurrent and bounded.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn engage_stops_fifty_sessions() {
    let mut world = World::new();
    let tasks: Vec<_> = (0..50).map(|_| world.add_task(TaskState::Running)).collect();
    let halt = halt_of(&world);
    let started = Instant::now();
    let report = halt.engage(user()).await.expect("engage");
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(report.stopped.len(), 50);
    assert_eq!(report.failed.len(), 0);
    let stops = world.spawner.stops();
    assert_eq!(stops.len(), 50);
    assert!(stops.iter().all(|(_, reason)| *reason == StopReason::Halt));
    assert_eq!(world.audit_count("halted"), 1);
    assert!(halt.is_engaged());
    let peak = world.spawner.max_in_flight();
    assert!(peak > 1 && peak <= STOP_CONCURRENCY, "peak of stops in flight: {peak}");
    assert!(tasks.iter().all(|t| world.state(&t.task) == TaskState::Halted));
}

/// 2: a session may not engage the halt.
#[tokio::test]
async fn session_cannot_engage() {
    let mut world = World::new();
    world.add_task(TaskState::Running);
    let halt = halt_of(&world);
    let by = Actor::Session(SessionId::new("s-001"));
    assert_eq!(halt.engage(by).await.unwrap_err(), OrchError::Forbidden);
    assert_eq!(world.spawner.stops().len(), 0);
    assert!(!halt.is_engaged());
    assert_eq!(world.halt_row(), None);
    assert_eq!(world.audit_count("halted"), 0);
}

/// 3: an engaged halt survives a restart; a released one does not.
#[tokio::test]
async fn engaged_halt_survives_load() {
    let world = World::new();
    let halt = halt_of(&world);
    halt.engage(user()).await.expect("engage");
    drop(halt);
    let again = halt_of(&world);
    assert!(again.is_engaged());
    again.release(user()).await.expect("release");
    drop(again);
    assert!(!halt_of(&world).is_engaged());
}

/// 4: the task is `halted` and its worktree directory is still on disk.
#[tokio::test]
async fn halted_task_keeps_its_worktree() {
    let mut world = World::new();
    let run = world.add_task(TaskState::Running);
    let halt = halt_of(&world);
    halt.engage(user()).await.expect("engage");
    assert_eq!(world.state(&run.task), TaskState::Halted);
    assert!(run.worktree.is_dir());
    assert_eq!(std::fs::read_to_string(run.worktree.join("out.txt")).unwrap(), "work in progress");
}

/// 5: release clears the flag and publishes the event, leaves the task `halted`, spawns nothing; only the explicit
/// `TaskEvent::Release` makes it `queued`.
#[tokio::test]
async fn release_does_not_restart_tasks() {
    let mut world = World::new();
    let run = world.add_task(TaskState::Running);
    let halt = halt_of(&world);
    let mut events = halt.subscribe();
    halt.engage(user()).await.expect("engage");
    halt.release(user()).await.expect("release");
    assert!(!halt.is_engaged());
    assert_eq!(world.halt_row(), Some(false));
    assert_eq!(world.state(&run.task), TaskState::Halted);
    assert_eq!(world.spawner.spawn_calls(), 0);
    assert_eq!(world.audit_count("released"), 1);
    assert_eq!(transition(TaskState::Halted, TaskEvent::Release).unwrap(), TaskState::Queued);
    let mut seen = Vec::new();
    while let Ok(event) = events.try_recv() {
        seen.push(event);
    }
    assert_eq!(
        seen.first(),
        Some(&OrchEvent::TaskState { task: run.task.clone(), state: TaskState::Halted })
    );
    assert_eq!(seen.last(), Some(&OrchEvent::Halted { engaged: false }));
    assert!(seen.contains(&OrchEvent::Halted { engaged: true }));
}

/// 6: a session may not release the halt.
#[tokio::test]
async fn session_cannot_release() {
    let world = World::new();
    let halt = halt_of(&world);
    halt.engage(user()).await.expect("engage");
    let by = Actor::Session(SessionId::new("s-001"));
    assert_eq!(halt.release(by).await.unwrap_err(), OrchError::Forbidden);
    assert!(halt.is_engaged());
    assert_eq!(world.halt_row(), Some(true));
    assert_eq!(world.audit_count("released"), 0);
}

/// 7: one failing stop does not stop the others; the report and the audit payload carry counts and ids only.
#[tokio::test]
async fn failed_stop_is_reported_not_raised() {
    let mut world = World::new();
    let runs: Vec<_> = (0..3).map(|_| world.add_task(TaskState::Running)).collect();
    world.spawner.fail_stop_of(&runs[1].session);
    let halt = halt_of(&world);
    let report = halt.engage(user()).await.expect("engage returns Ok");
    assert_eq!(report.stopped.len(), 2);
    assert_eq!(report.failed, vec![runs[1].session.clone()]);
    let audit = world.audit();
    let entry = audit.iter().find(|entry| entry.0 == "halted").expect("halted row");
    assert_eq!(entry.3["failed"], 1);
    assert_eq!(entry.3["stopped"], 2);
    assert_eq!(entry.3["failed_ids"][0], runs[1].session.as_str());
    assert_eq!(world.state(&runs[0].task), TaskState::Halted);
    assert_eq!(world.state(&runs[1].task), TaskState::Running);
    assert!(!entry.3.to_string().contains("engine said no"));
}

/// Hanging stops count as failed after the timeout; the total time stays within `ceil(N / 16) * timeout` plus slack
/// for the scheduler (real clock, 50 ms timeout). No task is left behind in the runtime.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hanging_stops_time_out_within_the_bound() {
    let mut world = World::new();
    let runs: Vec<_> = (0..50).map(|_| world.add_task(TaskState::Running)).collect();
    for run in runs.iter().take(20) {
        world.spawner.hang_stop_of(&run.session);
    }
    let timeout = Duration::from_millis(50);
    let halt = halt_of(&world).with_stop_timeout(timeout);
    let alive = tokio::runtime::Handle::current().metrics().num_alive_tasks();
    let started = Instant::now();
    let report = halt.engage(user()).await.expect("engage");
    let bound = timeout * 50_u32.div_ceil(u32::try_from(STOP_CONCURRENCY).unwrap());
    let took = started.elapsed();
    assert!(took >= timeout, "a hanging stop was not waited for: {took:?}");
    assert!(took <= bound + Duration::from_secs(1), "took {took:?}, bound {bound:?}");
    assert_eq!(report.failed.len(), 20);
    assert_eq!(report.stopped.len(), 30);
    assert_eq!(tokio::runtime::Handle::current().metrics().num_alive_tasks(), alive);
}

/// P0-6 (CAS): a task whose watcher already finished it (`review`) is not overwritten to `halted` by the
/// sweep — its session is stopped, its finished state stands.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn halt_does_not_overwrite_a_finished_task() {
    let mut world = World::new();
    let finished = world.add_task(TaskState::Review);
    let running = world.add_task(TaskState::Running);
    let halt = halt_of(&world);
    halt.engage(user()).await.expect("engage");
    assert_eq!(world.state(&finished.task), TaskState::Review, "the finished task keeps its review state");
    assert_eq!(world.state(&running.task), TaskState::Halted);
    assert!(world.spawner.stops().iter().any(|(session, _)| *session == finished.session));
}

/// P0-6 (no dead end): a `needs_input` task whose session the halt stops moves to `halted`, so after the
/// halt release it can be released back to the queue instead of stranding over a dead session.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn halt_moves_needs_input_to_halted() {
    let mut world = World::new();
    let waiting = world.add_task(TaskState::NeedsInput);
    let halt = halt_of(&world);
    halt.engage(user()).await.expect("engage");
    assert_eq!(world.state(&waiting.task), TaskState::Halted);
    assert!(world.spawner.stops().iter().any(|(session, _)| *session == waiting.session));
}
