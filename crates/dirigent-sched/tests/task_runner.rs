//! Acceptance tests 1 to 5 and 8 of CO6 (task runner), plus the failure and race paths of `run`. Tests 6 and 7 are in
//! `task_paths.rs`. The mutation tests 9 and 10 of the section were NOT run: fast mode skips mutations.
//!
//! The agent is played by `AgentSpawner` (`tests/support/task_world.rs`): the fake spawner writes `out.txt` into the
//! `cwd` it is given, as the scripted `dirigent-fake-agent` would (that binary has no write-file step), and the test
//! plays the turn events. The main repository must stay untouched in every test.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "support/fake_spawner.rs"]
mod fake_spawner;
#[path = "support/task_world.rs"]
mod task_world;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use dirigent_drivers::sandbox::SystemClock;
use dirigent_sched::budget::{RunKey, RunUsage, UsageSink};
use dirigent_sched::error::OrchError;
use dirigent_sched::spawn::StopReason;
use dirigent_sched::tasks::{LedgerMeter, RunRepair, TaskMeter};
use dirigent_types::diff::FileStatus;
use dirigent_types::{
    Actor, Origin, SandboxPolicy, SessionEventKind, SessionId, SessionState, StopReason as Turn,
};
use dirigent_types::{TaskBudget, TaskState};
use task_world::{World, user, wait_until};

async fn finish_turn(world: &World, session: &SessionId) {
    world.spawner.inner.emit(session, SessionEventKind::TurnEnded { stop_reason: Turn::EndTurn }).await;
}

/// 1: the worktree is under `<home>/tasks/<task>/`, the task is running, the main repository is untouched.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn run_creates_worktree_outside_main_repo() {
    let world = World::new();
    let service = world.service(true);
    let task = service.create(world.draft("add a file"), user()).await.expect("create");
    let run = service.run(&task, user()).await.expect("run");
    assert_eq!(world.state(&task), TaskState::Running);
    let row = world.store.orch().task_run(&run).expect("read").expect("row");
    let task_dir = world.home.join("tasks").join(task.as_str());
    assert_eq!(std::path::Path::new(&row.worktree_path), task_dir.join(run.as_str()));
    assert!(task_dir.join(run.as_str()).join("README.md").is_file());
    assert_eq!(row.branch, format!("dirigent/task/{}-{}", task.as_str(), run.as_str()));
    assert_eq!(row.session, Some(world.child(1)));
    assert_eq!(world.main_status(), "");
    let adds = world.git.adds.lock().expect("lock").clone();
    assert_eq!(adds.len(), 1);
    assert!(adds[0].1.path.starts_with(world.home.join("tasks")));
    assert_ne!(adds[0].1.path, adds[0].0, "the worktree is not the main repository");
    let spawns = world.spawner.inner.spawns();
    assert_eq!(spawns[0].cwd.as_deref(), Some(row.worktree_path.as_str()));
    assert_eq!(spawns[0].origin, Origin::Task { task_id: task.clone(), run_id: run.clone() });
    assert_eq!(world.audit().iter().filter(|a| a.0 == "created" && a.3 == run.as_str()).count(), 1);
}

/// 2: the agent writes `out.txt`, the session ends: `review`, the diff lists the file as added, main has no file.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn finished_run_goes_to_review_with_diff() {
    let world = World::new();
    let service = world.service(true);
    let task = service.create(world.draft("add out.txt"), user()).await.expect("create");
    service.run(&task, user()).await.expect("run");
    finish_turn(&world, &world.child(1)).await;
    world.spawner.inner.emit(&world.child(1), SessionEventKind::StateChanged(SessionState::Idle)).await;
    wait_until("review", || world.state(&task) == TaskState::Review).await;
    let diff = service.diff(&task).await.expect("diff");
    let out = diff.files.iter().find(|f| f.path == "out.txt").expect("out.txt listed");
    assert_eq!(out.status, FileStatus::Added);
    assert_eq!(diff.files.len(), 1);
    assert!(!world.repo.root().join("out.txt").exists());
    assert_eq!(world.main_status(), "");
    let run = world.store.orch().latest_task_run(&task).expect("read").expect("row");
    assert_eq!(run.outcome.as_deref(), Some("finished"));
}

/// 3: `sandbox = required` without an engine: the exact text, nothing created, the task stays `queued`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn required_sandbox_without_engine_creates_nothing() {
    let world = World::new();
    let service = world.service(false);
    let task = service.create(world.draft("needs sandbox"), user()).await.expect("create");
    let error = service.run(&task, user()).await.unwrap_err();
    assert_eq!(error, OrchError::SandboxUnavailable);
    assert!(error.to_string().contains(
        "enable a container engine in Settings or set this task to sandbox off (asks for confirmation)"
    ));
    assert_eq!(world.state(&task), TaskState::Queued);
    assert_eq!(world.run_count(), 0);
    assert!(!world.home.join("tasks").exists());
    assert_eq!(world.spawner.inner.spawns().len(), 0);
    assert_eq!(world.main_status(), "");
}

/// 4: `sandbox = off` is the user's choice only, and it is audited with the actor.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sandbox_off_needs_a_user_and_is_audited() {
    let world = World::new();
    let service = world.service(true);
    let mut draft = world.draft("no sandbox");
    draft.sandbox = SandboxPolicy::Off;
    let by_session = Actor::Session(SessionId::new("s-agent"));
    assert_eq!(service.create(draft.clone(), by_session).await.unwrap_err(), OrchError::NotAllowed);
    assert_eq!(world.audit().len(), 0);
    let task = service.create(draft, user()).await.expect("user may");
    let audit = world.audit();
    let entry = audit.iter().find(|a| a.0 == "sandbox_disabled").expect("sandbox_disabled row");
    assert_eq!((entry.1.as_str(), entry.2.as_str(), entry.3.as_str()), ("user", "u1", task.as_str()));
}

/// 5: an unfinished run with its worktree on disk is marked interrupted and nothing is removed; a missing worktree is
/// marked too; a row that names a path outside the root is refused; a directory without a row is never touched.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reconcile_marks_interrupted_and_deletes_nothing() {
    let world = World::new();
    let first = world.service(true);
    let present = first.create(world.draft("present"), user()).await.expect("create");
    let run_a = first.run(&present, user()).await.expect("run");
    let missing = first.create(world.draft("missing"), user()).await.expect("create");
    let run_b = first.run(&missing, user()).await.expect("run");
    let row_b = world.store.orch().task_run(&run_b).expect("read").expect("row");
    std::fs::remove_dir_all(&row_b.worktree_path).expect("remove worktree by hand");
    let orphan = world.home.join("tasks").join("orphan").join("run");
    std::fs::create_dir_all(&orphan).expect("orphan dir");
    std::fs::write(orphan.join("keep.txt"), "no row, no delete").expect("orphan file");
    let outside = world.dir.path().join("outside");
    std::fs::create_dir_all(&outside).expect("outside");
    std::fs::write(outside.join("keep.txt"), "x").expect("outside file");
    let evil = first.create(world.draft("evil"), user()).await.expect("create");
    let evil_run = dirigent_store::orch::NewTaskRun {
        id: dirigent_types::TaskRunId::new("evil-run"),
        task: evil.clone(),
        worktree_path: outside.to_string_lossy().into_owned(),
        branch: "dirigent/task/evil".to_owned(),
        base_commit: "abc".to_owned(),
        started_at_ms: 1,
    };
    world.store.orch().insert_task_run(&evil_run).expect("evil row");
    drop(first);
    let second = world.service(true);
    let repairs = second.reconcile().expect("reconcile");
    assert_eq!(repairs.len(), 3);
    assert!(repairs.iter().any(|repair| matches!(
        repair,
        RunRepair::MarkedInterrupted { run, task, worktree_present: true, session: Some(_) }
        if *run == run_a && *task == present
    )));
    assert!(repairs.iter().any(|repair| matches!(
        repair,
        RunRepair::MarkedInterrupted { run, task, worktree_present: false, session: Some(_) }
        if *run == run_b && *task == missing
    )));
    assert!(repairs.contains(&RunRepair::PathRefused { run: evil_run.id, task: evil }));
    let row_a = world.store.orch().task_run(&run_a).expect("read").expect("row");
    assert_eq!(row_a.outcome.as_deref(), Some("interrupted"));
    assert!(std::path::Path::new(&row_a.worktree_path).join("out.txt").is_file());
    assert_eq!((world.state(&present), world.state(&missing)), (TaskState::Failed, TaskState::Failed));
    assert!(orphan.join("keep.txt").is_file());
    assert!(outside.join("keep.txt").is_file());
    assert_eq!(second.reconcile().expect("again").len(), 0);
    assert_eq!(world.audit().iter().filter(|a| a.0 == "interrupted").count(), 3);
}

/// A sink that keeps the counts in memory.
#[derive(Clone, Default)]
struct MemorySink(Arc<std::sync::Mutex<std::collections::HashMap<RunKey, RunUsage>>>);

impl UsageSink for MemorySink {
    fn load(&self, run: &RunKey) -> Option<RunUsage> {
        self.0.lock().expect("lock").get(run).copied()
    }

    fn save(&self, run: &RunKey, usage: RunUsage) {
        self.0.lock().expect("lock").insert(run.clone(), usage);
    }
}

/// 8: the spawner gets the task's own budget; the meter is charged once per turn; the ledger stops a run over budget.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn budget_reaches_spawner_and_is_charged_per_turn() {
    let world = World::new();
    let service = world.service(true);
    let mut draft = world.draft("budgeted");
    draft.budget = TaskBudget { max_turns: 40, ..TaskBudget::default() };
    let task = service.create(draft, user()).await.expect("create");
    service.run(&task, user()).await.expect("run");
    assert_eq!(world.spawner.inner.spawns()[0].budget.max_turns, 40);
    for _ in 0..3 {
        finish_turn(&world, &world.child(1)).await;
    }
    wait_until("three charges", || world.meter.charges.load(Ordering::SeqCst) == 3).await;
    assert_eq!(world.meter.opened.lock().expect("lock").len(), 1);
    assert_eq!(world.state(&task), TaskState::Running);

    let ledger: Arc<dyn TaskMeter> = Arc::new(LedgerMeter::new(SystemClock, MemorySink::default()));
    let limited = world.service_with(true, ledger);
    let mut draft = world.draft("limited");
    draft.budget = TaskBudget { max_turns: 2, ..TaskBudget::default() };
    let task = limited.create(draft, user()).await.expect("create");
    limited.run(&task, user()).await.expect("run");
    assert_eq!(world.spawner.inner.spawns()[1].budget.max_turns, 2);
    for _ in 0..3 {
        finish_turn(&world, &world.child(2)).await;
    }
    wait_until("budget_exceeded", || world.state(&task) == TaskState::BudgetExceeded).await;
    assert!(world.spawner.inner.stops().contains(&(world.child(2), StopReason::Budget)));
}

/// A failed spawn removes the worktree and the branch, ends the row and fails the task; the main repo is untouched.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_spawn_cleans_up() {
    let world = World::new();
    let service = world.service(true);
    let task = service.create(world.draft("spawn fails"), user()).await.expect("create");
    world.spawner.inner.fail_next_spawn(dirigent_sched::spawn::SpawnError::Failed("boom".to_owned()));
    let error = service.run(&task, user()).await.unwrap_err();
    assert!(matches!(error, OrchError::Spawn(_)));
    assert_eq!(world.state(&task), TaskState::Failed);
    let row = world.store.orch().latest_task_run(&task).expect("read").expect("row");
    assert_eq!(row.outcome.as_deref(), Some("failed"));
    assert!(!std::path::Path::new(&row.worktree_path).exists());
    assert_eq!(world.repo.git(&["branch", "--list", "dirigent/*"]), "");
    assert_eq!(world.main_status(), "");
}

/// Two runs racing for one task start one run; a halt, a session and an unknown task are refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn run_is_exclusive_and_checked() {
    let world = World::new();
    let service = world.service(true);
    let task = service.create(world.draft("race"), user()).await.expect("create");
    let (a, b) = tokio::join!(service.run(&task, user()), service.run(&task, user()));
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    assert_eq!(world.run_count(), 1);
    assert_eq!(world.spawner.inner.spawns().len(), 1);
    let other = service.create(world.draft("other"), user()).await.expect("create");
    let session = Actor::Session(SessionId::new("s-agent"));
    assert_eq!(service.run(&other, session).await.unwrap_err(), OrchError::Forbidden);
    world.halt.0.store(true, Ordering::SeqCst);
    assert_eq!(service.run(&other, user()).await.unwrap_err(), OrchError::Halted);
    world.halt.0.store(false, Ordering::SeqCst);
    let ghost = dirigent_types::TaskId::new("ghost");
    assert_eq!(service.run(&ghost, user()).await.unwrap_err(), OrchError::NotFound);
    assert_eq!(world.state(&other), TaskState::Draft);
}
