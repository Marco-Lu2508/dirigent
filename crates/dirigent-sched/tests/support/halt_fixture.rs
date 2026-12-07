//! Fixture of the halt tests (CO8): a real store in a temporary directory, running task sessions with a worktree
//! directory on disk, a fixed clock and a spawner fake with an in-memory stop table (failing, hanging and counting
//! stops). Nothing here sleeps.
#![allow(dead_code)]

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use dirigent_drivers::ask::Clock;
use dirigent_sched::spawn::{SessionSpawner, SessionSpec, SpawnError, StopReason};
use dirigent_store::Store;
use dirigent_store::orch::{NewTask, insert_task};
use dirigent_store::projects::NewProject;
use dirigent_types::{
    Actor, AgentId, ForgeId, ForgeItemKind, ForgeSource, ProjectId, QuestionId, QuestionResolution,
    SessionEventKind, SessionId, SessionInfo, SessionState, TaskId, TaskState, UserId,
};
use futures::future::BoxFuture;
use rusqlite::Connection;
use tokio::sync::mpsc;

/// A clock that only moves when a test says so.
#[derive(Clone, Default)]
pub struct FixedClock(Arc<AtomicI64>);

impl Clock for FixedClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Default)]
struct Shared {
    stops: Mutex<Vec<(SessionId, StopReason)>>,
    fail: Mutex<HashSet<SessionId>>,
    hang: Mutex<HashSet<SessionId>>,
    spawns: AtomicUsize,
    in_flight: AtomicUsize,
    max_in_flight: AtomicUsize,
}

/// The spawner fake. Clones share one state. `stop` yields a few times so that concurrent stops overlap.
#[derive(Clone, Default)]
pub struct HaltSpawner(Arc<Shared>);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("fake spawner lock")
}

impl HaltSpawner {
    /// `stop` of this session returns an error.
    pub fn fail_stop_of(&self, id: &SessionId) {
        lock(&self.0.fail).insert(id.clone());
    }

    /// `stop` of this session never returns.
    pub fn hang_stop_of(&self, id: &SessionId) {
        lock(&self.0.hang).insert(id.clone());
    }

    pub fn stops(&self) -> Vec<(SessionId, StopReason)> {
        lock(&self.0.stops).clone()
    }

    pub fn spawn_calls(&self) -> usize {
        self.0.spawns.load(Ordering::SeqCst)
    }

    /// The most stops that were in flight at the same time.
    pub fn max_in_flight(&self) -> usize {
        self.0.max_in_flight.load(Ordering::SeqCst)
    }
}

impl SessionSpawner for HaltSpawner {
    fn spawn(&self, _spec: SessionSpec) -> BoxFuture<'_, Result<SessionId, SpawnError>> {
        Box::pin(async move {
            self.0.spawns.fetch_add(1, Ordering::SeqCst);
            Err(SpawnError::Failed("the halt fixture does not spawn".to_owned()))
        })
    }

    fn stop(&self, id: SessionId, reason: StopReason) -> BoxFuture<'_, Result<(), SpawnError>> {
        Box::pin(async move {
            let now = self.0.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.0.max_in_flight.fetch_max(now, Ordering::SeqCst);
            if lock(&self.0.hang).contains(&id) {
                std::future::pending::<()>().await;
            }
            for _ in 0..3 {
                tokio::task::yield_now().await;
            }
            self.0.in_flight.fetch_sub(1, Ordering::SeqCst);
            if lock(&self.0.fail).contains(&id) {
                return Err(SpawnError::Failed("engine said no".to_owned()));
            }
            lock(&self.0.stops).push((id, reason));
            Ok(())
        })
    }

    fn subscribe(
        &self,
        _id: SessionId,
    ) -> BoxFuture<'_, Result<mpsc::Receiver<SessionEventKind>, SpawnError>> {
        Box::pin(async move { Err(SpawnError::NotFound) })
    }

    fn answer(
        &self,
        _id: SessionId,
        _request: QuestionId,
        _resolution: QuestionResolution,
    ) -> BoxFuture<'_, Result<(), SpawnError>> {
        Box::pin(async move { Ok(()) })
    }
}

/// A running task with its session and its worktree directory.
pub struct RunningTask {
    pub task: TaskId,
    pub session: SessionId,
    pub worktree: PathBuf,
}

/// The store, the fakes and a project to hang tasks on.
pub struct World {
    pub dir: tempfile::TempDir,
    pub path: PathBuf,
    pub store: Arc<Store>,
    pub spawner: HaltSpawner,
    pub clock: FixedClock,
    project: ProjectId,
    next: u64,
}

pub fn user() -> Actor {
    Actor::User(UserId::new("u1"))
}

impl World {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("store.db");
        let store = Arc::new(Store::open(&path).expect("store"));
        let new = NewProject {
            path: dir.path().join("repo").to_string_lossy().into_owned(),
            name: "p".to_owned(),
            color: None,
            default_agent: None,
            sort_order: 0,
        };
        let project = store.add_project(&new, 1).expect("project").id;
        let clock = FixedClock::default();
        clock.0.store(5_000, Ordering::SeqCst);
        Self { dir, path, store, spawner: HaltSpawner::default(), clock, project, next: 0 }
    }

    /// Adds a task in `state` with a run on a new session and a worktree directory holding one file.
    pub fn add_task(&mut self, state: TaskState) -> RunningTask {
        self.next += 1;
        let n = self.next;
        let source = ForgeSource::new(
            ForgeId::parse("gh").expect("forge id"),
            ForgeItemKind::Issue,
            n,
            format!("https://example.test/issues/{n}"),
        )
        .expect("source");
        let new = NewTask {
            project: self.project.clone(),
            title: format!("task {n}"),
            prompt_hash: "00".to_owned(),
            base_branch: "main".to_owned(),
            source,
        };
        let task = insert_task(&self.store, &user(), &new, state).expect("task");
        let session = SessionId::new(format!("s-{n:03}"));
        let info = SessionInfo {
            id: session.clone(),
            agent_id: AgentId::new("agent"),
            title: format!("run {n}"),
            cwd: "/tmp/work".to_owned(),
            state: SessionState::Running,
            created_at_ms: 1,
            updated_at_ms: 1,
            project_id: None,
            archived_at_ms: None,
            forked_from: None,
            activity: None,
            agent_session_id: None,
            profile: None,
        };
        self.store.insert_session(&info).expect("session");
        let worktree = self.dir.path().join(format!("wt-{n}"));
        std::fs::create_dir_all(&worktree).expect("worktree dir");
        std::fs::write(worktree.join("out.txt"), "work in progress").expect("worktree file");
        let conn = Connection::open(&self.path).expect("raw connection");
        conn.execute(
            "INSERT INTO task_runs (id, task_id, session_id, worktree_path, branch, base_commit, started_at)
             VALUES (?1, ?2, ?3, ?4, 'dirigent/task/x', 'abc', 1)",
            rusqlite::params![
                format!("run-{n}"),
                task.as_str(),
                session.as_str(),
                worktree.to_string_lossy()
            ],
        )
        .expect("run row");
        RunningTask { task, session, worktree }
    }

    /// Adds an idle session row, the parent of a delegation.
    pub fn add_session(&self, id: &str) -> SessionId {
        let info = SessionInfo {
            id: SessionId::new(id),
            agent_id: AgentId::new("agent-p"),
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
        };
        self.store.insert_session(&info).expect("insert session");
        info.id
    }

    pub fn state(&self, task: &TaskId) -> TaskState {
        dirigent_store::orch::task_state(&self.store, task).expect("read").expect("task exists")
    }

    /// The audit log: `(action, actor_kind, subject, payload)`, oldest first.
    pub fn audit(&self) -> Vec<(String, String, String, serde_json::Value)> {
        let conn = Connection::open(&self.path).expect("raw connection");
        let mut stmt = conn
            .prepare("SELECT action, actor_kind, subject_id, payload_json FROM orch_audit ORDER BY seq")
            .expect("prepare");
        stmt.query_map([], |row| {
            let payload: String = row.get(3)?;
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, serde_json::from_str(&payload).expect("json")))
        })
        .expect("query")
        .map(|row| row.expect("row"))
        .collect()
    }

    pub fn audit_count(&self, action: &str) -> usize {
        self.audit().iter().filter(|entry| entry.0 == action).count()
    }

    /// The saved halt row: `Some(engaged)`.
    pub fn halt_row(&self) -> Option<bool> {
        self.store.orch().load_halt().expect("halt row").map(|record| record.engaged)
    }
}
