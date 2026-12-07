//! Fakes and fixtures of the orchestration route tests (CO7): a spawner that records its calls, a merge port that
//! counts, a manual clock, and helpers that write sessions, projects and tasks straight into the store.
#![allow(dead_code)]

use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use dirigent_drivers::ask::Clock;
use dirigent_git::GitError;
use dirigent_sched::spawn::{CHILD_EVENT_CAPACITY, SessionSpawner, SessionSpec, SpawnError, StopReason};
use dirigent_sched::tasks::{MergeOutcome, MergePort};
use dirigent_store::Store;
use dirigent_store::orch::{NewDraftTask, NewTaskRun};
use dirigent_store::projects::NewProject;
use dirigent_types::{
    Actor, AgentId, AskPolicy, ProjectId, QuestionId, QuestionKind, QuestionRequest, QuestionResolution,
    SandboxPolicy, SessionEventKind, SessionId, SessionInfo, SessionState, TaskBudget, TaskId, TaskRunId,
    TaskState, TranscriptItem, UserId,
};
use futures::future::BoxFuture;
use tokio::sync::mpsc;

/// A clock that only moves when a test says so.
#[derive(Default)]
pub struct ManualClock(AtomicI64);

impl ManualClock {
    pub fn advance_ms(&self, ms: i64) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst) + 1_000
    }
}

#[derive(Default)]
struct Calls {
    spawns: Vec<SessionSpec>,
    stops: Vec<SessionId>,
    answers: Vec<(SessionId, QuestionId, QuestionResolution)>,
    receivers: std::collections::HashMap<SessionId, mpsc::Receiver<SessionEventKind>>,
    senders: Vec<mpsc::Sender<SessionEventKind>>,
}

/// A spawner that writes the session row of a spawned child and records every call. Bind it to the store of the
/// server after the server started.
#[derive(Clone, Default)]
pub struct FakeSpawner {
    store: Arc<OnceLock<Arc<Store>>>,
    calls: Arc<Mutex<Calls>>,
}

impl FakeSpawner {
    pub fn bind(&self, store: Arc<Store>) {
        let _ = self.store.set(store);
    }

    fn calls(&self) -> MutexGuard<'_, Calls> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn spawns(&self) -> Vec<SessionSpec> {
        self.calls().spawns.clone()
    }

    pub fn stops(&self) -> Vec<SessionId> {
        self.calls().stops.clone()
    }

    pub fn answers(&self) -> Vec<(SessionId, QuestionId, QuestionResolution)> {
        self.calls().answers.clone()
    }
}

impl SessionSpawner for FakeSpawner {
    fn spawn(&self, spec: SessionSpec) -> BoxFuture<'_, Result<SessionId, SpawnError>> {
        Box::pin(async move {
            let store = self.store.get().ok_or_else(|| SpawnError::Failed("not bound".to_owned()))?;
            let (tx, rx) = mpsc::channel(CHILD_EVENT_CAPACITY);
            let mut calls = self.calls();
            calls.spawns.push(spec.clone());
            let id = SessionId::new(format!("fake-{}", calls.spawns.len()));
            calls.receivers.insert(id.clone(), rx);
            calls.senders.push(tx);
            drop(calls);
            store.insert_session(&session_info(id.as_str(), spec.target.agent.as_str())).expect("insert");
            Ok(id)
        })
    }

    fn stop(&self, id: SessionId, _reason: StopReason) -> BoxFuture<'_, Result<(), SpawnError>> {
        Box::pin(async move {
            self.calls().stops.push(id);
            Ok(())
        })
    }

    fn subscribe(
        &self,
        id: SessionId,
    ) -> BoxFuture<'_, Result<mpsc::Receiver<SessionEventKind>, SpawnError>> {
        Box::pin(async move { self.calls().receivers.remove(&id).ok_or(SpawnError::NotFound) })
    }

    fn answer(
        &self,
        id: SessionId,
        request: QuestionId,
        resolution: QuestionResolution,
    ) -> BoxFuture<'_, Result<(), SpawnError>> {
        Box::pin(async move {
            self.calls().answers.push((id, request, resolution));
            Ok(())
        })
    }
}

/// A merge port that counts its calls and always merges cleanly.
#[derive(Clone, Default)]
pub struct CountingMerge(Arc<Mutex<Vec<(String, String)>>>);

impl CountingMerge {
    /// `(target, source)` of every merge.
    pub fn calls(&self) -> Vec<(String, String)> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl MergePort for CountingMerge {
    fn merge(
        &self,
        _repo: std::path::PathBuf,
        target: String,
        source: String,
    ) -> BoxFuture<'_, Result<MergeOutcome, GitError>> {
        Box::pin(async move {
            self.0.lock().unwrap_or_else(PoisonError::into_inner).push((target, source));
            Ok(MergeOutcome::Clean)
        })
    }
}

fn session_info(id: &str, agent: &str) -> SessionInfo {
    SessionInfo {
        id: SessionId::new(id),
        agent_id: AgentId::new(agent),
        title: id.to_owned(),
        cwd: "/tmp/work".to_owned(),
        state: SessionState::Idle,
        created_at_ms: 1,
        updated_at_ms: 1,
        project_id: None,
        archived_at_ms: None,
        forked_from: None,
        activity: None,
        agent_session_id: None,
        profile: None,
    }
}

/// Writes an idle session row; `parent` makes it an agent-started child of that session.
pub fn add_session(store: &Store, id: &str, agent: &str, parent: Option<&str>) -> SessionId {
    store.insert_session(&session_info(id, agent)).expect("insert session");
    if let Some(parent) = parent {
        store
            .set_session_origin(&SessionId::new(id), Some(&SessionId::new(parent)), "agent")
            .expect("origin");
    }
    SessionId::new(id)
}

/// Registers `dir` as a project.
pub fn add_project(store: &Store, dir: &Path) -> ProjectId {
    let new = NewProject {
        path: dir.display().to_string(),
        name: "p".to_owned(),
        color: None,
        default_agent: None,
        sort_order: 0,
    };
    store.add_project(&new, 1).expect("project").id
}

/// A task in `state` with one run (branch in the task namespace); `session` becomes the session of the run.
pub fn add_task(store: &Store, project: &ProjectId, state: TaskState, session: Option<&SessionId>) -> TaskId {
    let draft = NewDraftTask {
        project: project.clone(),
        title: "Fix it".to_owned(),
        prompt_hash: "00".to_owned(),
        prompt: "write out.txt".to_owned(),
        base_branch: "main".to_owned(),
        budget: TaskBudget::default(),
        ask: AskPolicy::FailClosed,
        sandbox: SandboxPolicy::Required,
    };
    let task = store.orch().insert_draft_task(&draft, &Actor::User(UserId::new("local")), 1).expect("task");
    store.orch().set_task_state(&task, state).expect("state");
    let run = TaskRunId::new(format!("run-{}", task.as_str()));
    let new = NewTaskRun {
        id: run.clone(),
        task: task.clone(),
        worktree_path: "/nowhere".to_owned(),
        branch: format!("dirigent/task/{}-{}", task.as_str(), run.as_str()),
        base_commit: "abc".to_owned(),
        started_at_ms: 1,
    };
    store.orch().insert_task_run(&new).expect("run");
    if let Some(session) = session {
        store.orch().set_run_session(&run, session).expect("run session");
    }
    task
}

/// Adds an open question `id` to the transcript of `session`.
pub fn ask_question(store: &Store, session: &SessionId, id: &str) {
    let request = QuestionRequest {
        id: QuestionId::new(id),
        message: "Which one?".to_owned(),
        kind: QuestionKind::Text,
        resolution: None,
    };
    let item = SessionEventKind::ItemAdded(TranscriptItem::Question(request));
    store.append_events(session, &[item]).expect("append");
}
