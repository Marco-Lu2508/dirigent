//! Fixture of the task runner tests (CO6): a real git fixture repository, a temporary `DIRIGENT_HOME`, a file store, the
//! fake spawner that plays the agent (it writes one file into the session's `cwd` when it is spawned), a clock that only
//! moves when told, and a meter that counts. Nothing here sleeps except the polling helper.
#![allow(dead_code, clippy::expect_used, clippy::unwrap_used, clippy::unused_self)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dirigent_drivers::ask::Clock;
use dirigent_git::testkit::FixtureRepo;
use dirigent_git::worktree::WorktreeAddSpec;
use dirigent_git::{GitConfig, GitError, runner::GitRunner};
use dirigent_sched::budget::BudgetVerdict;
use dirigent_sched::delegation::HaltCheck;
use dirigent_sched::spawn::{SessionSpawner, SessionSpec, SpawnError, StopReason};
use dirigent_sched::tasks::service::StaticProbe;
use dirigent_sched::tasks::{GitPort, RealGit, TaskConfig, TaskMeter, TaskService};
use dirigent_store::Store;
use dirigent_store::projects::NewProject;
use dirigent_types::diff::DiffFiles;
use dirigent_types::{
    Actor, AgentId, AgentRef, AskPolicy, ProjectId, QuestionId, QuestionResolution, SandboxPolicy,
    SessionEventKind, SessionId, TaskBudget, TaskDraft, TaskId, TaskRunId, TaskState, UserId,
};
use futures::future::BoxFuture;
use rusqlite::Connection;
use tokio::sync::mpsc;

use crate::fake_spawner::FakeSpawner;

/// A clock that only moves when a test says so.
#[derive(Clone, Default)]
pub struct FixedClock(Arc<AtomicI64>);

impl Clock for FixedClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// The halt flag of the tests.
#[derive(Default)]
pub struct TestHalt(pub AtomicBool);

impl HaltCheck for TestHalt {
    fn is_engaged(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Counts the charges and remembers the opened budgets.
#[derive(Default)]
pub struct CountingMeter {
    pub opened: Mutex<Vec<(TaskRunId, TaskBudget)>>,
    pub charges: AtomicUsize,
}

impl TaskMeter for CountingMeter {
    fn open(&self, run: &TaskRunId, budget: TaskBudget) {
        self.opened.lock().expect("meter lock").push((run.clone(), budget));
    }

    fn charge_turn(&self, _run: &TaskRunId) -> BudgetVerdict {
        self.charges.fetch_add(1, Ordering::SeqCst);
        BudgetVerdict::Ok
    }
}

/// The real git port that records every `worktree_add` it is asked for.
#[derive(Clone)]
pub struct SpyGit {
    real: RealGit,
    pub adds: Arc<Mutex<Vec<(PathBuf, WorktreeAddSpec)>>>,
}

impl GitPort for SpyGit {
    fn base_commit(&self, repo: PathBuf, branch: String) -> BoxFuture<'_, Result<String, GitError>> {
        self.real.base_commit(repo, branch)
    }

    fn worktree_add(&self, repo: PathBuf, spec: WorktreeAddSpec) -> BoxFuture<'_, Result<(), GitError>> {
        self.adds.lock().expect("spy lock").push((repo.clone(), spec.clone()));
        self.real.worktree_add(repo, spec)
    }

    fn worktree_dirty_files(
        &self,
        repo: PathBuf,
        path: PathBuf,
    ) -> BoxFuture<'_, Result<Vec<String>, GitError>> {
        self.real.worktree_dirty_files(repo, path)
    }

    fn worktree_remove(
        &self,
        repo: PathBuf,
        path: PathBuf,
        force: bool,
    ) -> BoxFuture<'_, Result<(), GitError>> {
        self.real.worktree_remove(repo, path, force)
    }

    fn delete_branch(&self, repo: PathBuf, branch: String) -> BoxFuture<'_, Result<(), GitError>> {
        self.real.delete_branch(repo, branch)
    }

    fn diff(&self, worktree: PathBuf, base_commit: String) -> BoxFuture<'_, Result<DiffFiles, GitError>> {
        self.real.diff(worktree, base_commit)
    }
}

/// The scripted agent: it writes `out.txt` into the working directory of the session it is given, then the test
/// plays the turn events through [`FakeSpawner::emit`].
#[derive(Clone)]
pub struct AgentSpawner {
    pub inner: FakeSpawner,
    pub write: bool,
}

impl SessionSpawner for AgentSpawner {
    fn spawn(&self, spec: SessionSpec) -> BoxFuture<'_, Result<SessionId, SpawnError>> {
        Box::pin(async move {
            if let (true, Some(cwd)) = (self.write, &spec.cwd) {
                std::fs::write(Path::new(cwd).join("out.txt"), "written by the fake agent\n")
                    .map_err(|e| SpawnError::Failed(e.to_string()))?;
            }
            self.inner.spawn(spec).await
        })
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
        r: QuestionResolution,
    ) -> BoxFuture<'_, Result<(), SpawnError>> {
        self.inner.answer(id, request, r)
    }
}

pub type Service = TaskService<SpyGit, AgentSpawner, FixedClock>;

/// Everything one test needs.
pub struct World {
    pub dir: tempfile::TempDir,
    pub home: PathBuf,
    pub db: PathBuf,
    pub repo: FixtureRepo,
    pub store: Arc<Store>,
    pub spawner: AgentSpawner,
    pub git: SpyGit,
    pub clock: FixedClock,
    pub halt: Arc<TestHalt>,
    pub meter: Arc<CountingMeter>,
    pub project: ProjectId,
}

pub fn user() -> Actor {
    Actor::User(UserId::new("u1"))
}

impl World {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = std::fs::canonicalize(dir.path()).expect("canonical tempdir");
        let home = base.join("home");
        let db = base.join("store.db");
        let repo = FixtureRepo::new();
        repo.write_bytes("README.md", b"# fixture\n");
        let _ = repo.git(&["add", "README.md"]);
        let _ = repo.git(&["commit", "-q", "-m", "initial"]);
        let store = Arc::new(Store::open(&db).expect("store"));
        let root = std::fs::canonicalize(repo.root()).expect("canonical repo");
        let new = NewProject {
            path: root.to_string_lossy().into_owned(),
            name: "fixture".to_owned(),
            color: None,
            default_agent: None,
            sort_order: 0,
        };
        let project = store.add_project(&new, 1).expect("project").id;
        let runner = GitRunner::new(GitConfig { home: base.join("git-home"), ..GitConfig::default() });
        let git = SpyGit { real: RealGit::new(runner), adds: Arc::new(Mutex::new(Vec::new())) };
        let spawner = AgentSpawner { inner: FakeSpawner::new(Arc::clone(&store)), write: true };
        Self {
            dir,
            home,
            db,
            repo,
            store,
            spawner,
            git,
            clock: FixedClock::default(),
            halt: Arc::new(TestHalt::default()),
            meter: Arc::new(CountingMeter::default()),
            project,
        }
    }

    /// A service over the fakes. `engine` answers the sandbox probe.
    pub fn service(&self, engine: bool) -> Service {
        self.service_with(engine, Arc::clone(&self.meter) as Arc<dyn TaskMeter>)
    }

    pub fn service_with(&self, engine: bool, meter: Arc<dyn TaskMeter>) -> Service {
        let config = TaskConfig {
            home: self.home.clone(),
            agent: AgentRef { agent: AgentId::new("agent"), profile: None },
        };
        TaskService::new(
            Arc::clone(&self.store),
            self.git.clone(),
            self.spawner.clone(),
            self.clock.clone(),
            Arc::clone(&self.halt) as Arc<dyn HaltCheck>,
            meter,
            Arc::new(StaticProbe(engine)),
            config,
        )
    }

    pub fn draft(&self, title: &str) -> TaskDraft {
        TaskDraft {
            project: self.project.clone(),
            title: title.to_owned(),
            prompt: "write out.txt".to_owned(),
            base_branch: "main".to_owned(),
            budget: TaskBudget::default(),
            ask: AskPolicy::FailClosed,
            sandbox: SandboxPolicy::Required,
        }
    }

    pub fn state(&self, task: &TaskId) -> TaskState {
        self.store.orch().task_row(task).expect("read").expect("task exists").state
    }

    /// `git status --porcelain` of the main repository.
    pub fn main_status(&self) -> String {
        self.repo.git(&["status", "--porcelain"])
    }

    /// The audit log: `(action, actor_kind, actor_id, subject, payload)`, oldest first.
    pub fn audit(&self) -> Vec<(String, String, String, String, serde_json::Value)> {
        let conn = Connection::open(&self.db).expect("raw connection");
        let mut stmt = conn
            .prepare(
                "SELECT action, actor_kind, actor_id, subject_id, payload_json FROM orch_audit ORDER BY seq",
            )
            .expect("prepare");
        stmt.query_map([], |row| {
            let payload: String = row.get(4)?;
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                serde_json::from_str(&payload).expect("json"),
            ))
        })
        .expect("query")
        .map(|row| row.expect("row"))
        .collect()
    }

    pub fn run_count(&self) -> i64 {
        let conn = Connection::open(&self.db).expect("raw connection");
        conn.query_row("SELECT COUNT(*) FROM task_runs", [], |row| row.get(0)).expect("count")
    }

    pub fn child(&self, n: usize) -> SessionId {
        SessionId::new(format!("child-{n}"))
    }
}

/// Polls `check` until it holds; fails after 20 s (a deadline, not a wait).
pub async fn wait_until(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}
