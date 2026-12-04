//! Install jobs: one per agent at a time (a second request gets the running job), two at once overall, cancel
//! tokens, and progress fan-out to any number of listeners.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};

use dirigent_types::catalog::{JobKind, JobPhase, JobState, JobView};
use dirigent_types::ids::AgentId;
use tokio::sync::{Semaphore, broadcast, watch};
use tokio_util::sync::CancellationToken;

use crate::fetch::Progress;
use crate::install::{InstallEvents, InstalledRecord, now_ms};
use crate::install_error::InstallError;

/// How many jobs run at once.
pub const MAX_RUNNING: usize = 2;
/// How many finished jobs `list` still reports.
const KEEP_FINISHED: usize = 50;

/// The outcome of a job, shared by everyone who waits for it.
pub type JobResult = Result<InstalledRecord, Arc<InstallError>>;

struct Job {
    view: watch::Sender<JobView>,
    result: watch::Sender<Option<JobResult>>,
    token: CancellationToken,
}

#[derive(Default)]
struct State {
    running: HashMap<AgentId, Arc<Job>>,
    finished: VecDeque<JobView>,
    seq: u64,
}

struct Inner {
    state: Mutex<State>,
    limit: Arc<Semaphore>,
    events: broadcast::Sender<JobView>,
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// The job table.
#[derive(Clone)]
pub struct Jobs {
    inner: Arc<Inner>,
}

impl Default for Jobs {
    fn default() -> Self {
        Self::new()
    }
}

impl Jobs {
    /// An empty table that runs [`MAX_RUNNING`] jobs at once.
    #[must_use]
    pub fn new() -> Self {
        let (events, _) = broadcast::channel(256);
        let inner = Inner {
            state: Mutex::new(State::default()),
            limit: Arc::new(Semaphore::new(MAX_RUNNING)),
            events,
        };
        Self { inner: Arc::new(inner) }
    }

    /// Every state change of every job, as a view. A slow receiver misses events (`Lagged`) and should re-list.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<JobView> {
        self.inner.events.subscribe()
    }

    /// Running and queued jobs, then recently finished ones, newest last.
    #[must_use]
    pub fn list(&self) -> Vec<JobView> {
        let state = self.inner.state();
        let mut views: Vec<JobView> = state.finished.iter().cloned().collect();
        views.extend(state.running.values().map(|job| job.view.borrow().clone()));
        views.sort_by_key(|v| (v.started_at_ms, v.job_id.clone()));
        views
    }

    /// Cancels a queued or running job. Its work future is dropped, which kills child processes and removes
    /// staging. False when no such job is running.
    #[must_use]
    pub fn cancel(&self, job_id: &str) -> bool {
        let state = self.inner.state();
        match state.running.values().find(|job| job.view.borrow().job_id == job_id) {
            Some(job) => {
                job.token.cancel();
                true
            }
            None => false,
        }
    }

    /// The future need not be `Send`.
    ///
    /// Starts `work` for `agent`, unless a job for that agent is already running: then the running job is returned
    /// and `work` is dropped unused. The job waits in state `Queued` until fewer than two others run.
    pub fn submit<F, Fut>(&self, agent: AgentId, kind: JobKind, work: F) -> JobHandle
    where
        F: FnOnce(JobContext) -> Fut + Send + 'static,
        Fut: Future<Output = Result<InstalledRecord, InstallError>> + 'static,
    {
        let mut state = self.inner.state();
        if let Some(job) = state.running.get(&agent) {
            return JobHandle { job: Arc::clone(job) };
        }
        state.seq += 1;
        let view = JobView {
            job_id: format!("job-{}", state.seq),
            agent_id: agent.clone(),
            kind,
            state: JobState::Queued,
            phase: None,
            bytes_done: 0,
            bytes_total: None,
            message: None,
            error: None,
            started_at_ms: now_ms(),
            finished_at_ms: None,
        };
        let job = Arc::new(Job {
            view: watch::channel(view.clone()).0,
            result: watch::channel(None).0,
            token: CancellationToken::new(),
        });
        state.running.insert(agent.clone(), Arc::clone(&job));
        drop(state);
        let _ = self.inner.events.send(view);
        let ctx = JobContext { job: Arc::clone(&job), inner: Arc::clone(&self.inner) };
        tokio::spawn(run(Arc::clone(&self.inner), agent, ctx, work));
        JobHandle { job }
    }
}

async fn run<F, Fut>(inner: Arc<Inner>, agent: AgentId, ctx: JobContext, work: F)
where
    F: FnOnce(JobContext) -> Fut + Send + 'static,
    Fut: Future<Output = Result<InstalledRecord, InstallError>> + 'static,
{
    let token = ctx.job.token.clone();
    let permit = tokio::select! {
        permit = Arc::clone(&inner.limit).acquire_owned() => permit.ok(),
        () = token.cancelled() => None,
    };
    let outcome: Option<JobResult> = match permit {
        None => None,
        Some(_permit) => {
            ctx.update(|v| v.state = JobState::Running);
            let (work_ctx, token) = (ctx.clone(), token.clone());
            // The install future borrows non-`Sync` progress callbacks, so it is not `Send`. It runs on its own
            // blocking thread, driven by the runtime; cancelling drops it there.
            let handle = tokio::runtime::Handle::current();
            let joined = tokio::task::spawn_blocking(move || {
                handle.block_on(async move {
                    tokio::select! {
                        result = work(work_ctx) => Some(result.map_err(Arc::new)),
                        () = token.cancelled() => None,
                    }
                })
            })
            .await;
            match joined {
                Ok(outcome) => outcome,
                Err(e) => {
                    Some(Err(Arc::new(InstallError::Io(std::io::Error::other(format!("job failed: {e}"))))))
                }
            }
        }
    };
    let result = outcome.unwrap_or_else(|| Err(Arc::new(InstallError::Cancelled)));
    ctx.update(|v| {
        v.finished_at_ms = Some(now_ms());
        match &result {
            Ok(_) => v.state = JobState::Succeeded,
            Err(e) if matches!(**e, InstallError::Cancelled) => v.state = JobState::Cancelled,
            Err(e) => {
                v.state = JobState::Failed;
                v.error = Some(e.to_string());
            }
        }
    });
    let mut state = inner.state();
    state.running.remove(&agent);
    state.finished.push_back(ctx.job.view.borrow().clone());
    while state.finished.len() > KEEP_FINISHED {
        state.finished.pop_front();
    }
    drop(state);
    ctx.job.result.send_replace(Some(result));
}

/// What a running job's work receives: progress reporting.
#[derive(Clone)]
pub struct JobContext {
    job: Arc<Job>,
    inner: Arc<Inner>,
}

impl JobContext {
    /// Changes the view and broadcasts the new one. The broadcast happens inside the modification, before the watch
    /// receivers are woken: a watcher that sees the new view can then rely on its event being in the channel already.
    fn update(&self, change: impl FnOnce(&mut JobView)) {
        self.job.view.send_modify(|view| {
            change(view);
            let _ = self.inner.events.send(view.clone());
        });
    }

    /// Sets the free-text progress message.
    pub fn message(&self, text: &str) {
        self.update(|v| v.message = Some(text.to_owned()));
    }
}

impl InstallEvents for JobContext {
    fn phase(&self, phase: JobPhase) {
        self.update(|v| {
            v.phase = Some(phase);
            v.bytes_done = 0;
            v.bytes_total = None;
        });
    }

    fn progress(&self, progress: Progress) {
        self.update(|v| {
            v.bytes_done = progress.downloaded;
            v.bytes_total = progress.total;
        });
    }
}

/// A way to follow, wait for and cancel one job.
#[derive(Clone)]
pub struct JobHandle {
    job: Arc<Job>,
}

impl JobHandle {
    /// The job's current view.
    #[must_use]
    pub fn view(&self) -> JobView {
        self.job.view.borrow().clone()
    }

    /// The job's id.
    #[must_use]
    pub fn id(&self) -> String {
        self.view().job_id
    }

    /// A receiver that wakes on every change of this job's view.
    #[must_use]
    pub fn watch(&self) -> watch::Receiver<JobView> {
        self.job.view.subscribe()
    }

    /// Cancels the job.
    pub fn cancel(&self) {
        self.job.token.cancel();
    }

    /// Waits for the job to end and returns its outcome. Every waiter of one job gets the same record.
    pub async fn wait(&self) -> JobResult {
        let mut rx = self.job.result.subscribe();
        loop {
            if let Some(result) = rx.borrow_and_update().clone() {
                return result;
            }
            if rx.changed().await.is_err() {
                return Err(Arc::new(InstallError::Cancelled));
            }
        }
    }
}
