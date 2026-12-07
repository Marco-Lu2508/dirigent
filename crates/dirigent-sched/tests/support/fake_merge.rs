//! Fixture of the review tests (CO9): a fake [`MergePort`] that records its calls, a spawner wrapper that records the
//! resolutions it is given (the shared fake only keeps the question ids), and helpers that bring a task to `review` or
//! `needs_input` with a real worktree of the CO6 fixture.
#![allow(dead_code, clippy::expect_used, clippy::unwrap_used)]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use dirigent_git::GitError;
use dirigent_sched::delegation::HaltCheck;
use dirigent_sched::spawn::{SessionSpawner, SessionSpec, SpawnError, StopReason};
use dirigent_sched::tasks::service::StaticProbe;
use dirigent_sched::tasks::{MergeOutcome, MergePort, TaskConfig, TaskMeter, TaskService};
use dirigent_types::{
    AgentId, AgentRef, QuestionId, QuestionKind, QuestionRequest, QuestionResolution, SessionEventKind,
    SessionId, SessionState, StopReason as Turn, TaskId, TaskRunId, TaskState, TranscriptItem,
};
use futures::future::BoxFuture;
use tokio::sync::mpsc;

use crate::task_world::{AgentSpawner, FixedClock, SpyGit, World, user, wait_until};

/// One call of the fake merge: `(repo, target, source)`.
pub type MergeCall = (PathBuf, String, String);

/// A [`MergePort`] that records its calls and answers with a fixed outcome.
pub struct FakeMerge {
    pub calls: Mutex<Vec<MergeCall>>,
    outcome: MergeOutcome,
}

impl FakeMerge {
    pub fn clean() -> Arc<Self> {
        Arc::new(Self { calls: Mutex::new(Vec::new()), outcome: MergeOutcome::Clean })
    }

    pub fn conflicts(paths: &[&str]) -> Arc<Self> {
        let outcome = MergeOutcome::Conflicts(paths.iter().map(|p| (*p).to_owned()).collect());
        Arc::new(Self { calls: Mutex::new(Vec::new()), outcome })
    }

    pub fn calls(&self) -> Vec<MergeCall> {
        self.calls.lock().expect("calls lock").clone()
    }
}

impl MergePort for FakeMerge {
    fn merge(
        &self,
        repo: PathBuf,
        target: String,
        source: String,
    ) -> BoxFuture<'_, Result<MergeOutcome, GitError>> {
        self.calls.lock().expect("calls lock").push((repo, target, source));
        let outcome = self.outcome.clone();
        Box::pin(async move { Ok(outcome) })
    }
}

/// The scripted agent spawner that also records every answer it is handed.
#[derive(Clone)]
pub struct RecSpawner {
    pub inner: AgentSpawner,
    pub answers: Arc<Mutex<Vec<(SessionId, QuestionId, QuestionResolution)>>>,
    pub fail_answer: Arc<Mutex<bool>>,
}

impl RecSpawner {
    pub fn answered(&self) -> Vec<(SessionId, QuestionId, QuestionResolution)> {
        self.answers.lock().expect("answers lock").clone()
    }
}

impl SessionSpawner for RecSpawner {
    fn spawn(&self, spec: SessionSpec) -> BoxFuture<'_, Result<SessionId, SpawnError>> {
        self.inner.spawn(spec)
    }

    fn stop(&self, id: SessionId, reason: StopReason) -> BoxFuture<'_, Result<(), SpawnError>> {
        self.inner.stop(id, reason)
    }

    fn subscribe(
        &self,
        id: SessionId,
    ) -> BoxFuture<'_, Result<mpsc::Receiver<SessionEventKind>, SpawnError>> {
        self.inner.subscribe(id)
    }

    fn answer(
        &self,
        id: SessionId,
        request: QuestionId,
        resolution: QuestionResolution,
    ) -> BoxFuture<'_, Result<(), SpawnError>> {
        Box::pin(async move {
            if *self.fail_answer.lock().expect("fail lock") {
                return Err(SpawnError::Failed("the session is gone".to_owned()));
            }
            self.answers.lock().expect("answers lock").push((id, request, resolution));
            Ok(())
        })
    }
}

pub type ReviewService = TaskService<SpyGit, RecSpawner, FixedClock>;

/// A service over the world's fakes, with `merge` as its merge port when given.
pub fn review_service(world: &World, merge: Option<Arc<dyn MergePort>>) -> (ReviewService, RecSpawner) {
    let spawner = RecSpawner {
        inner: world.spawner.clone(),
        answers: Arc::new(Mutex::new(Vec::new())),
        fail_answer: Arc::new(Mutex::new(false)),
    };
    let config = TaskConfig {
        home: world.home.clone(),
        agent: AgentRef { agent: AgentId::new("agent"), profile: None },
    };
    let service = TaskService::new(
        Arc::clone(&world.store),
        world.git.clone(),
        spawner.clone(),
        world.clock.clone(),
        Arc::clone(&world.halt) as Arc<dyn HaltCheck>,
        Arc::clone(&world.meter) as Arc<dyn TaskMeter>,
        Arc::new(StaticProbe(true)),
        config,
    );
    let service = match merge {
        Some(port) => service.with_merge_port(port),
        None => service,
    };
    (service, spawner)
}

/// Creates a task, runs it and plays the agent's end of turn: the task is in `review` with a real worktree.
pub async fn to_review(world: &World, service: &ReviewService) -> (TaskId, TaskRunId) {
    let task = service.create(world.draft("review me"), user()).await.expect("create");
    let run = service.run(&task, user()).await.expect("run");
    let session = world.child(1);
    world.spawner.inner.emit(&session, SessionEventKind::TurnEnded { stop_reason: Turn::EndTurn }).await;
    world.spawner.inner.emit(&session, SessionEventKind::StateChanged(SessionState::Idle)).await;
    wait_until("review", || world.state(&task) == TaskState::Review).await;
    (task, run)
}

/// A running task whose session asks the open question `q1`; the task is moved to `needs_input`.
pub async fn to_needs_input(world: &World, service: &ReviewService) -> (TaskId, SessionId) {
    let task = service.create(world.draft("ask me"), user()).await.expect("create");
    service.run(&task, user()).await.expect("run");
    let session = world.child(1);
    let question = QuestionRequest {
        id: QuestionId::new("q1"),
        message: "which one?".to_owned(),
        kind: QuestionKind::Text,
        resolution: None,
    };
    world
        .store
        .append_events(&session, &[SessionEventKind::ItemAdded(TranscriptItem::Question(question))])
        .expect("question");
    let moved = world.store.orch().swap_task_state(&task, TaskState::Running, TaskState::NeedsInput);
    assert!(moved.expect("swap"));
    (task, session)
}
