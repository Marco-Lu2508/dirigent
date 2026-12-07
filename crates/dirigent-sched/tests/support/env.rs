//! Shared setup of the delegation tests: a real store in a temporary directory, the fake spawner, a clock that only
//! moves when a test advances it, a fake halt flag and a bounded sink. Nothing here sleeps.
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::time::Duration;

use dirigent_drivers::ask::Clock;
use dirigent_sched::delegation::{ChannelSink, DelegationService, DelegationSummary, HaltCheck, Published};
use dirigent_store::Store;
use dirigent_types::{
    AgentId, AgentRef, AskPolicy, DelegationId, DelegationRequest, SandboxPolicy, SessionId, SessionInfo,
    SessionState, TaskBudget,
};
use rusqlite::Connection;
use tokio::sync::mpsc;

use crate::fake_spawner::FakeSpawner;

/// A clock that moves only when a test says so.
#[derive(Clone, Default)]
pub struct FakeClock(Arc<AtomicI64>);

impl FakeClock {
    pub fn advance_ms(&self, by: i64) {
        self.0.fetch_add(by, Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// The halt flag of the tests.
#[derive(Default)]
pub struct FakeHalt(AtomicBool);

impl FakeHalt {
    pub fn engage(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl HaltCheck for FakeHalt {
    fn is_engaged(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

pub type Service = DelegationService<FakeSpawner, FakeClock>;

/// Everything one test needs.
pub struct Env {
    pub _dir: tempfile::TempDir,
    pub path: PathBuf,
    pub store: Arc<Store>,
    pub spawner: FakeSpawner,
    pub clock: FakeClock,
    pub halt: Arc<FakeHalt>,
    pub svc: Service,
    pub rx: mpsc::Receiver<Published>,
    pub live: Arc<AtomicUsize>,
}

impl Env {
    /// An environment whose sink holds `sink_capacity` published items.
    pub fn with_sink(sink_capacity: usize) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("store.db");
        let store = Arc::new(Store::open(&path).expect("store"));
        let spawner = FakeSpawner::new(Arc::clone(&store));
        let clock = FakeClock::default();
        clock.advance_ms(1_000);
        let halt = Arc::new(FakeHalt::default());
        let (sink, rx) = ChannelSink::new(sink_capacity);
        let svc = DelegationService::new(
            Arc::clone(&store),
            spawner.clone(),
            Arc::clone(&halt) as Arc<dyn HaltCheck>,
            Arc::new(sink),
            clock.clone(),
        );
        let live = svc.live_counter();
        Self { _dir: dir, path, store, spawner, clock, halt, svc, rx, live }
    }

    pub fn new() -> Self {
        Self::with_sink(64)
    }

    /// Adds a session row; `parent` makes it an agent-started child of that session.
    pub fn add_session(&self, id: &str, agent: &str, parent: Option<&str>) -> SessionId {
        let info = SessionInfo {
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
        };
        self.store.insert_session(&info).expect("insert session");
        if let Some(parent) = parent {
            let parent = SessionId::new(parent);
            self.store.set_session_origin(&info.id, Some(&parent), "agent").expect("origin");
        }
        info.id
    }

    /// A request of `parent` to run `agent` with the default budget.
    pub fn request(parent: &SessionId, agent: &str) -> DelegationRequest {
        DelegationRequest {
            parent: parent.clone(),
            target: AgentRef { agent: AgentId::new(agent), profile: None },
            prompt: "do the work".to_owned(),
            budget: TaskBudget::default(),
            ask: AskPolicy::FailClosed,
            sandbox: SandboxPolicy::Off,
        }
    }

    /// Starts a delegation of the parent `p` (agent `agent-p`) to `agent-a`; returns the id and the child session.
    pub async fn start_basic(&self) -> (DelegationId, SessionId, SessionId) {
        let parent = self.add_session("p", "agent-p", None);
        let id = self.svc.start(Self::request(&parent, "agent-a")).await.expect("start");
        let child = self.spawner.children().pop().expect("a child exists");
        (id, parent, child)
    }

    /// The next published item; fails the test after five seconds.
    pub async fn next(&mut self) -> Published {
        tokio::time::timeout(Duration::from_secs(5), self.rx.recv())
            .await
            .expect("something is published within five seconds")
            .expect("the sink is open")
    }

    /// Reads published items until the summary; returns the progress events before it and the summary.
    pub async fn until_summary(&mut self) -> (Vec<Published>, DelegationSummary) {
        let mut before = Vec::new();
        loop {
            match self.next().await {
                Published::Summary(summary) => return (before, summary),
                other @ Published::Progress(..) => before.push(other),
            }
        }
    }

    /// Waits until every forwarder task is gone (polling with a deadline, no sleep).
    pub async fn wait_no_forwarders(&self) {
        wait_zero(&self.live).await;
    }

    /// Everything the audit log holds: `(action, actor_kind, actor_id, subject, payload)`.
    pub fn audit(&self) -> Vec<(String, String, String, String, serde_json::Value)> {
        let conn = Connection::open(&self.path).expect("raw connection");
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
}

/// Polls `counter` until it is zero; panics after five seconds.
pub async fn wait_zero(counter: &AtomicUsize) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while counter.load(Ordering::SeqCst) != 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "forwarder tasks leaked: {}",
            counter.load(Ordering::SeqCst)
        );
        tokio::task::yield_now().await;
    }
}
