//! Session manager: creates agent sessions, persists and publishes their events, and routes commands to the drivers.
//!
//! Every event of a session goes through one path: under the session's lock, the batch is appended to the store and
//! then published to the hub. A transcript read takes the same lock, so a transcript and the event stream never
//! overlap or leave a gap.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::catalog::AgentDirectory;
use dirigent_drivers::{AgentDriver, DriverError, SessionCommand, StartSession};
use dirigent_protocol::api::ErrorCode;
use dirigent_store::{Store, StoreError};
use dirigent_types::{
    AgentBinding, AgentCapabilities, AgentId, NoticeLevel, SessionEventKind, SessionId, SessionInfo,
    SessionState, TranscriptItem,
};
use tokio::sync::{Mutex, mpsc};

mod eager;

use crate::app::{AppParts, AppState};
use crate::error::HttpError;
use crate::hooks::{SessionHook, TurnTracker, run_after, run_filters};
use crate::hub::EventHub;

/// Largest number of events appended to the store in one call.
pub const BATCH_LIMIT: usize = 256;

/// Failure reason recorded when an agent's event stream ends without a terminal state.
pub const UNEXPECTED_STOP: &str = "agent stopped unexpectedly";

/// Milliseconds since the Unix epoch.
#[must_use]
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// Runs a store call on the blocking pool and maps its errors to HTTP errors.
pub(crate) async fn blocking<T, F>(f: F) -> Result<T, HttpError>
where
    F: FnOnce() -> Result<T, StoreError> + Send + 'static,
    T: Send + 'static,
{
    match tokio::task::spawn_blocking(f).await {
        Ok(result) => result.map_err(HttpError::from),
        Err(err) => {
            tracing::error!(error = %err, "blocking store task failed");
            Err(HttpError::internal())
        }
    }
}

/// Per-session runtime state, held only while the session is known to this process.
pub(crate) struct Live {
    /// Serialises "append and publish" and "load transcript and read the sequence" for this session.
    pub(crate) lock: Arc<Mutex<()>>,
    /// Command channel into the driver. `None` until the driver has started.
    pub(crate) commands: Option<mpsc::Sender<SessionCommand>>,
    /// What the agent supports, known once the driver started. `None` until then.
    pub(crate) caps: Option<AgentCapabilities>,
    /// The agent's own session id, when known. Read by CV-25 when resuming.
    #[allow(dead_code)]
    pub(crate) agent_session_id: Option<String>,
    /// Turn tracking for the hooks; kept per session across batches.
    pub(crate) turns: TurnTracker,
    /// True from storing a batch that makes the session idle until its hooks have run. In that gap the stored state
    /// already says `Idle` while the queue has not yet decided to pause or to send; see [`SessionManager::is_settling`].
    pub(crate) settling: bool,
    /// Start generation of this live entry. A start task that outlives its entry (resume timed out at exactly
    /// the handshake limit, a retry replaced the entry) compares generations and drops its handle instead of
    /// installing a second driver — or failing the replacement — so one session never runs two agents.
    pub(crate) generation: u64,
}

/// What a client asks for when it creates a session.
#[derive(Debug, Clone)]
pub struct NewSession {
    /// Agent to run.
    pub agent_id: AgentId,
    /// Working directory; the project folder, else the default workspace, when `None`.
    pub cwd: Option<String>,
    /// Project the session belongs to.
    pub project_id: Option<dirigent_types::ProjectId>,
    /// Agent profile to run under; `None` is the agent's default.
    pub profile: Option<String>,
    /// Agent session to continue instead of starting fresh.
    pub resume: Option<AgentBinding>,
    /// Overrides `sandbox.mode` for this session: `Some(true)` runs it in the workspace's container.
    pub sandbox: Option<bool>,
}

/// Owns every live session: the drivers, the store, the event hub and the session hooks.
pub struct SessionManager {
    directory: Arc<dyn AgentDirectory>,
    store: Arc<Store>,
    hub: Arc<EventHub>,
    default_cwd: PathBuf,
    hooks: Vec<Arc<dyn SessionHook>>,
    live: StdMutex<HashMap<SessionId, Live>>,
    /// Woken whenever a session's `settling` flag goes false, so a reader that waits for the hooks of a batch does
    /// not poll. See [`SessionManager::wait_settled`].
    settled: tokio::sync::Notify,
    /// The server state the hooks receive, held weakly because the state owns this manager. Set once by
    /// [`crate::app::AppState::new_with_hooks`].
    state: OnceLock<Weak<AppParts>>,
    /// Monotonic source of [`Live::generation`] values.
    generations: AtomicU64,
}

impl SessionManager {
    /// A manager over the given directory and hooks. `default_cwd` is used by sessions that do not name a directory.
    #[must_use]
    pub fn new(
        directory: Arc<dyn AgentDirectory>,
        store: Arc<Store>,
        hub: Arc<EventHub>,
        default_cwd: PathBuf,
        hooks: Vec<Arc<dyn SessionHook>>,
    ) -> Self {
        Self {
            directory,
            store,
            hub,
            default_cwd,
            hooks,
            live: StdMutex::new(HashMap::new()),
            settled: tokio::sync::Notify::new(),
            state: OnceLock::new(),
            generations: AtomicU64::new(0),
        }
    }

    /// The next [`Live::generation`] for a fresh live entry.
    pub(crate) fn next_generation(&self) -> u64 {
        self.generations.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Waits until the hooks of the session's last stored batch have run (`settling` is false).
    ///
    /// A batch is published before its `after` hooks run, and the usage hook stores the session detail there, so a
    /// reader that was woken by the published `Idle` could otherwise read a detail that lacks the batch's usage or
    /// commands. The wait only bounds a hook that hangs; it never decides an outcome.
    pub(crate) async fn wait_settled(&self, id: &SessionId) {
        let wait = async {
            loop {
                let mut notified = std::pin::pin!(self.settled.notified());
                notified.as_mut().enable();
                if !self.is_settling(id) {
                    return;
                }
                notified.await;
            }
        };
        let _ = tokio::time::timeout(std::time::Duration::from_secs(30), wait).await;
    }

    /// Gives the manager the server state its hooks receive. Called once, while the state is assembled.
    pub(crate) fn attach_state(&self, state: Weak<AppParts>) {
        let _ = self.state.set(state);
    }

    /// The server state, if it is still alive. `None` once the server has stopped: hooks are then skipped.
    fn server_state(&self) -> Option<AppState> {
        let parts = self.state.get().and_then(Weak::upgrade);
        if parts.is_none() {
            tracing::debug!("server state is gone or not attached; skipping session hooks");
        }
        parts.map(AppState::from_parts)
    }

    /// Whether this process runs the session's driver (or is still starting it).
    #[must_use]
    pub fn is_live(&self, id: &SessionId) -> bool {
        self.live_map().contains_key(id)
    }

    /// Whether a batch that made the session idle is stored but its hooks have not finished. Callers that act on an
    /// idle state (the queue sending a message at once) treat such a session as busy.
    #[must_use]
    pub(crate) fn is_settling(&self, id: &SessionId) -> bool {
        self.live_map().get(id).is_some_and(|live| live.settling)
    }

    /// The command channel and capabilities of a running session. `None` while it is starting or unknown here.
    #[must_use]
    pub fn live_commands(&self, id: &SessionId) -> Option<(mpsc::Sender<SessionCommand>, AgentCapabilities)> {
        let map = self.live_map();
        let live = map.get(id)?;
        Some((live.commands.clone()?, live.caps.unwrap_or_default()))
    }

    /// The session's lock, if this process runs it.
    pub(crate) fn lock_of(&self, id: &SessionId) -> Option<Arc<Mutex<()>>> {
        self.live_map().get(id).map(|live| Arc::clone(&live.lock))
    }

    /// Records server-originated events for a live session: persisted kinds are stored, the rest only published.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown session, `Internal` when the store append fails.
    #[allow(dead_code)] // first called by the feature tasks (CV-12 on)
    pub(crate) async fn emit(&self, id: &SessionId, kinds: Vec<SessionEventKind>) -> Result<(), HttpError> {
        let lock =
            self.lock_of(id).ok_or_else(|| HttpError::new(ErrorCode::NotFound, "session not found"))?;
        let _guard = lock.lock().await;
        self.persist_and_publish(id, kinds).await
    }

    /// Resolves an agent to a driver for `cwd` without creating a session (the commit-message run starts its own).
    ///
    /// # Errors
    /// The directory's error: unknown agent, or an agent that cannot run now.
    pub(crate) async fn prepare_agent(
        &self,
        id: &AgentId,
        cwd: &std::path::Path,
        sandbox: Option<bool>,
    ) -> Result<crate::catalog::PreparedAgent, crate::catalog::DirectoryError> {
        self.directory.prepare(id, cwd, sandbox).await
    }

    /// The configured agents, in no particular order.
    #[must_use]
    pub fn agents(&self) -> Vec<dirigent_types::AgentInfo> {
        self.directory.list()
    }

    /// The driver of one configured agent.
    #[must_use]
    pub(crate) fn driver(&self, id: &AgentId) -> Option<Arc<dyn AgentDriver>> {
        self.directory.driver(id)
    }

    /// Every configured driver, in no particular order.
    #[must_use]
    pub(crate) fn drivers(&self) -> Vec<Arc<dyn AgentDriver>> {
        self.directory.fixed_drivers()
    }

    /// The event hub this manager publishes to.
    #[must_use]
    pub fn hub(&self) -> &Arc<EventHub> {
        &self.hub
    }

    /// Creates a session: stores it in `Starting`, publishes `Created`, then starts the driver in a background task.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown agent, `AgentUnavailable` for one that failed its preflight, `Internal` for store
    /// failures.
    pub async fn create(
        self: &Arc<Self>,
        agent_id: AgentId,
        cwd: Option<String>,
    ) -> Result<SessionInfo, HttpError> {
        self.create_with(NewSession {
            agent_id,
            cwd,
            project_id: None,
            profile: None,
            resume: None,
            sandbox: None,
        })
        .await
    }

    /// Creates a session with every option: project, profile and resume. Same steps as [`SessionManager::create`].
    ///
    /// # Errors
    ///
    /// As [`SessionManager::create`], plus `NotFound` for an unknown project and `BadRequest` for a folder outside it.
    pub async fn create_with(self: &Arc<Self>, request: NewSession) -> Result<SessionInfo, HttpError> {
        let NewSession { agent_id, cwd, project_id, profile, resume, sandbox } = request;
        let name = self
            .directory
            .list()
            .into_iter()
            .find(|info| info.id == agent_id)
            .map(|info| info.name)
            .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "agent not found"))?;
        let (cwd, project_id) = self.resolve_location(cwd, project_id).await?;
        let prepared = self.directory.prepare(&agent_id, &cwd, sandbox).await?;
        // An agent that can need a sign-in or a container starts before the session exists, so that failure is the
        // answer of this request and leaves nothing behind.
        let crate::catalog::PreparedAgent { driver, mut start, eager, sandbox_fallback } = prepared;
        let started = if eager {
            start.resume.clone_from(&resume);
            start.profile.clone_from(&profile);
            Some(self.start_eager(&agent_id, &name, driver.as_ref(), start.clone()).await?)
        } else {
            None
        };
        let now = now_ms();
        let info = SessionInfo {
            id: SessionId::new(uuid::Uuid::now_v7().to_string()),
            agent_id,
            title: name,
            cwd: cwd.display().to_string(),
            state: SessionState::Starting,
            created_at_ms: now,
            updated_at_ms: now,
            project_id,
            archived_at_ms: None,
            forked_from: None,
            activity: None,
            agent_session_id: resume.as_ref().map(|binding| binding.agent_session_id.clone()),
            profile: profile.clone(),
        };
        let lock = Arc::new(Mutex::new(()));
        {
            // Hold the session lock across insert and publish so no other event can be numbered before `Created`.
            let _guard = lock.lock().await;
            let row = info.clone();
            let binding = resume.clone();
            let store = Arc::clone(&self.store);
            blocking(move || {
                store.insert_session(&row)?;
                if let Some(binding) = binding {
                    store.set_agent_binding(&row.id, Some(&binding))?;
                }
                // Persist the sandbox choice with the row: resume and fork re-apply it instead of
                // losing it (a sandboxed session must never silently restart on the host).
                store.set_session_sandbox(&row.id, sandbox)?;
                Ok(())
            })
            .await?;
            let mut kinds = vec![SessionEventKind::Created(info.clone())];
            if let Some(why) = &sandbox_fallback {
                // No silent host fallback: the warning names the session, and the same fact is recorded in the
                // session itself as a notice, so anyone opening the transcript sees the agent runs unsandboxed.
                tracing::warn!(
                    target: "sandbox",
                    session = %info.id,
                    agent = %info.agent_id,
                    cwd = %info.cwd,
                    reason = %why,
                    "SANDBOX UNAVAILABLE: session runs UNSANDBOXED on the host filesystem (configure a sandbox endpoint or set DIRIGENT_SANDBOX_DEFAULT=0 to silence this default)"
                );
                kinds.push(SessionEventKind::ItemAdded(TranscriptItem::Notice {
                    level: NoticeLevel::Warning,
                    text: format!(
                        "Sandbox unavailable ({why}): this session runs unsandboxed on the host filesystem. \
                         Configure a sandbox endpoint, or set DIRIGENT_SANDBOX_DEFAULT=0 to turn the sandbox \
                         default off explicitly."
                    ),
                }));
            }
            self.persist_and_publish(&info.id, kinds).await?;
        }
        let generation = self.next_generation();
        self.live_map().insert(
            info.id.clone(),
            Live {
                lock,
                commands: started.as_ref().map(|s| s.commands.clone()),
                caps: started.as_ref().map(|s| s.capabilities),
                agent_session_id: started.as_ref().and_then(|s| s.agent_session_id.clone()),
                turns: TurnTracker::default(),
                settling: false,
                generation,
            },
        );
        let manager = Arc::clone(self);
        let id = info.id.clone();
        if let Some(started) = started {
            tokio::spawn(async move { manager.run_started(id, started).await });
        } else {
            tokio::spawn(async move {
                manager.start_driver(driver, id, start, resume, profile, generation).await;
            });
        }
        Ok(info)
    }

    /// Starts the driver of a fork that `create_fork` already stored. The fork has no agent binding yet and runs
    /// in the source's folder and profile. `prepared` carries the driver and start parameters the directory
    /// resolved with the source's stored sandbox choice, so the fork attaches exactly like the source ran.
    pub(crate) fn launch_fork(self: &Arc<Self>, info: &SessionInfo, prepared: crate::catalog::PreparedAgent) {
        let crate::catalog::PreparedAgent { driver, start, .. } = prepared;
        let generation = self.next_generation();
        self.live_map().insert(
            info.id.clone(),
            Live {
                lock: Arc::new(Mutex::new(())),
                commands: None,
                caps: None,
                agent_session_id: None,
                turns: TurnTracker::default(),
                settling: false,
                generation,
            },
        );
        let manager = Arc::clone(self);
        let id = info.id.clone();
        let profile = info.profile.clone();
        tokio::spawn(async move { manager.start_driver(driver, id, start, None, profile, generation).await });
    }

    /// Works out where a session runs. A project supplies the default folder; an explicit folder must lie inside
    /// the project's. Without a project the folder is the requested one or the server's default workspace.
    async fn resolve_location(
        &self,
        cwd: Option<String>,
        project_id: Option<dirigent_types::ProjectId>,
    ) -> Result<(PathBuf, Option<dirigent_types::ProjectId>), HttpError> {
        let Some(project_id) = project_id else {
            return Ok((cwd.map_or_else(|| self.default_cwd.clone(), PathBuf::from), None));
        };
        let store = Arc::clone(&self.store);
        let pid = project_id.clone();
        let project = blocking(move || store.get_project(&pid))
            .await?
            .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "project not found"))?;
        let folder = PathBuf::from(&project.path);
        let cwd = match cwd {
            None => folder,
            Some(requested) => {
                let requested = PathBuf::from(requested);
                if !requested.starts_with(&folder) {
                    return Err(HttpError::new(
                        ErrorCode::BadRequest,
                        "the working directory must lie inside the project folder",
                    ));
                }
                requested
            }
        };
        Ok((cwd, Some(project_id)))
    }

    /// The store shared by every session.
    pub(crate) fn store(&self) -> &Arc<Store> {
        &self.store
    }

    /// Locks the live map. A poisoned lock only holds plain data, so the inner value is still usable.
    pub(crate) fn live_map(&self) -> std::sync::MutexGuard<'_, HashMap<SessionId, Live>> {
        self.live.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Persists a batch and publishes it, in order. Callers must hold the session's lock.
    ///
    /// The batch is appended with one store call; if it contains a `StateChanged`, the last one is also written
    /// to the session row in the same blocking task. Nothing is published unless the append succeeded.
    pub(crate) async fn persist_and_publish(
        &self,
        id: &SessionId,
        kinds: Vec<SessionEventKind>,
    ) -> Result<(), HttpError> {
        let last_state = kinds.iter().rev().find_map(|k| match k {
            SessionEventKind::StateChanged(state) => Some(state.clone()),
            _ => None,
        });
        let store = Arc::clone(&self.store);
        let log_id = id.clone();
        let log: Vec<SessionEventKind> = kinds.iter().filter(|k| k.persists_in_log()).cloned().collect();
        blocking(move || {
            store.append_events(&log_id, &log)?;
            if let Some(state) = last_state {
                store.update_session_state(&log_id, &state, now_ms())?;
            }
            Ok(())
        })
        .await?;
        for kind in kinds {
            self.hub.publish(dirigent_types::SessionEvent { session_id: id.clone(), kind });
        }
        Ok(())
    }

    /// Forwards driver events until the channel closes. Drains whatever is ready (at most [`BATCH_LIMIT`]) and
    /// commits it as one batch under the session lock.
    async fn forward(
        self: Arc<Self>,
        id: SessionId,
        lock: Arc<Mutex<()>>,
        early: Vec<SessionEventKind>,
        mut events: mpsc::Receiver<SessionEventKind>,
    ) {
        let mut last_state: Option<SessionState> = None;
        let mut early = std::collections::VecDeque::from(early);
        loop {
            let Some(first) = (match early.pop_front() {
                Some(kind) => Some(kind),
                None => events.recv().await,
            }) else {
                break;
            };
            let mut batch = vec![first];
            while batch.len() < BATCH_LIMIT {
                match early.pop_front().map_or_else(|| events.try_recv().ok(), Some) {
                    Some(kind) => batch.push(kind),
                    None => break,
                }
            }
            crate::titles::gate_agent_titles(&self.store, &id, &mut batch).await;
            run_filters(&self.hooks, &id, &mut batch).await;
            for kind in &batch {
                if let SessionEventKind::StateChanged(state) = kind {
                    last_state = Some(state.clone());
                }
            }
            let ended = batch.iter().any(|k| matches!(k, SessionEventKind::Closed));
            let settles =
                batch.iter().any(|k| matches!(k, SessionEventKind::StateChanged(SessionState::Idle)));
            let turn_end = self.live_map().get_mut(&id).and_then(|live| {
                live.settling |= settles;
                live.turns.observe(&batch)
            });
            let stored = batch.clone();
            let guard = lock.lock().await;
            if let Err(err) = self.persist_and_publish(&id, batch).await {
                tracing::error!(session = %id, error = %err.0.message, "failed to record session events");
            }
            drop(guard);
            let state = self.server_state();
            run_after(&self.hooks, state.as_ref(), &id, turn_end, &stored).await;
            if settles && let Some(live) = self.live_map().get_mut(&id) {
                live.settling = false;
                self.settled.notify_waiters();
            }
            if ended {
                break;
            }
        }
        // The stream ended. Without a terminal state the agent is gone; record that so the session is never busy forever.
        if !matches!(last_state, Some(SessionState::Closed | SessionState::Failed { .. })) {
            self.record_unexpected_stop(&id, &lock).await;
        }
        // Remove only our own entry: a replaced generation (retry after a timed-out start) owns the map
        // slot now and must not be evicted by this forwarder ending.
        {
            let mut map = self.live_map();
            if map.get(&id).is_some_and(|live| Arc::ptr_eq(&live.lock, &lock)) {
                map.remove(&id);
            }
        }
    }

    /// Marks a session failed because its agent's event stream ended without a terminal state.
    async fn record_unexpected_stop(&self, id: &SessionId, lock: &Arc<Mutex<()>>) {
        let reason = UNEXPECTED_STOP.to_owned();
        let kinds = vec![
            SessionEventKind::ItemAdded(TranscriptItem::Notice {
                level: NoticeLevel::Error,
                text: reason.clone(),
            }),
            SessionEventKind::StateChanged(SessionState::Failed { reason }),
        ];
        let stored = kinds.clone();
        {
            let _guard = lock.lock().await;
            if let Err(err) = self.persist_and_publish(id, kinds).await {
                tracing::error!(session = %id, error = %err.0.message, "failed to record unexpected stop");
                return;
            }
        }
        // Hooks see every batch that is stored, including the one that records a vanished agent.
        let state = self.server_state();
        run_after(&self.hooks, state.as_ref(), id, None, &stored).await;
    }

    /// Marks a session failed after its driver could not start or died: records a notice and `Failed` state.
    /// A start whose generation has been replaced (a retry already owns the session) records nothing: the
    /// failure belongs to the superseded start, not to the running replacement.
    pub(crate) async fn fail_session(&self, id: &SessionId, err: &DriverError, generation: u64) {
        let lock = self
            .live_map()
            .get(id)
            .and_then(|live| (live.generation == generation).then(|| Arc::clone(&live.lock)));
        let Some(lock) = lock else { return };
        let _guard = lock.lock().await;
        let reason = err.to_string();
        let kinds = vec![
            SessionEventKind::ItemAdded(TranscriptItem::Notice {
                level: NoticeLevel::Error,
                text: reason.clone(),
            }),
            SessionEventKind::StateChanged(SessionState::Failed { reason }),
        ];
        if let Err(store_err) = self.persist_and_publish(id, kinds).await {
            tracing::error!(session = %id, error = %store_err.0.message, "failed to record failure");
        }
        if let Some(live) = self.live_map().get_mut(id)
            && live.generation == generation
        {
            live.commands = None;
        }
    }

    /// Looks up a session's command channel and lock; `NotFound` if it is unknown to this process.
    pub(crate) fn handle_of(
        &self,
        id: &SessionId,
    ) -> Result<(mpsc::Sender<SessionCommand>, Arc<Mutex<()>>), HttpError> {
        let map = self.live_map();
        let live = map.get(id).ok_or_else(|| HttpError::new(ErrorCode::NotFound, "session not found"))?;
        let commands = live
            .commands
            .clone()
            .ok_or_else(|| HttpError::new(ErrorCode::Conflict, "session is still starting"))?;
        Ok((commands, Arc::clone(&live.lock)))
    }

    /// Starts the driver of a stored session again and re-attaches it to its agent session through the stored binding.
    /// Does nothing when the session is already live. Returns `false` when it cannot be re-attached: unknown, no
    /// stored binding, or an agent that is not configured.
    ///
    /// # Errors
    ///
    /// Fails if the store cannot be read.
    pub(crate) async fn reattach(self: &Arc<Self>, id: &SessionId) -> Result<bool, HttpError> {
        let store = Arc::clone(&self.store);
        let lookup = id.clone();
        let (info, binding) =
            blocking(move || Ok((store.get_session(&lookup)?, store.agent_binding(&lookup)?))).await?;
        let (Some(info), Some(binding)) = (info, binding) else {
            return Ok(false);
        };
        let Some(driver) = self.driver(&info.agent_id) else {
            return Ok(false);
        };
        {
            // Check and insert under one lock, so two concurrent resumes start one driver.
            let mut map = self.live_map();
            if map.contains_key(id) {
                return Ok(true);
            }
            let generation = self.next_generation();
            map.insert(
                id.clone(),
                Live {
                    lock: Arc::new(Mutex::new(())),
                    commands: None,
                    caps: None,
                    agent_session_id: Some(binding.agent_session_id.clone()),
                    turns: TurnTracker::default(),
                    settling: false,
                    generation,
                },
            );
            let manager = Arc::clone(self);
            let id = id.clone();
            let start = StartSession::new(&info.cwd);
            let profile = info.profile.clone();
            tokio::spawn(async move {
                manager.start_driver(driver, id, start, Some(binding), profile, generation).await;
            });
        }
        Ok(true)
    }

    /// Runs in a background task: starts the driver, installs its command channel and runs the forwarder.
    /// `resume` re-attaches to an earlier agent session when set. `generation` is the live entry's start
    /// generation: if a retry replaced the entry while this start was running, the finished handle is
    /// dropped (its command channel closes, which stops that agent) instead of installed as a second
    /// driver under a new lock — one session, one agent, one lock.
    pub(crate) async fn start_driver(
        self: Arc<Self>,
        driver: Arc<dyn AgentDriver>,
        id: SessionId,
        mut params: StartSession,
        resume: Option<AgentBinding>,
        profile: Option<String>,
        generation: u64,
    ) {
        params.resume = resume;
        params.profile = profile;
        let handle = match driver.start_session(params).await {
            Ok(handle) => handle,
            Err(err) => {
                self.fail_session(&id, &err, generation).await;
                return;
            }
        };
        let dirigent_drivers::SessionHandle { capabilities, agent_session_id, commands, events } = handle;
        let lock = {
            let mut map = self.live_map();
            match map.get_mut(&id) {
                Some(live) if live.generation == generation => {
                    live.commands = Some(commands);
                    live.caps = Some(capabilities);
                    live.agent_session_id.clone_from(&agent_session_id);
                    Arc::clone(&live.lock)
                }
                // Superseded (or already ended): drop the handle. Dropping `commands`/`events` closes
                // the driver actor, which shuts its agent down — no second process survives.
                _ => return,
            }
        };
        if let Some(state) = self.server_state() {
            crate::lifecycle::on_driver_started(&state, &id, capabilities, agent_session_id).await;
        }
        self.forward(id, lock, Vec::new(), events).await;
    }
}

#[cfg(test)]
mod emit_tests {
    //! `emit` is crate-private, so its acceptance test (CV-07 test 7) lives next to it.
    #![allow(clippy::expect_used, clippy::unwrap_used)]
    use super::*;
    use crate::catalog::FixedDirectory;
    use dirigent_types::{ContextUsage, SessionEventKind, SessionId, SessionState};

    fn manager(store: Arc<Store>) -> Arc<SessionManager> {
        Arc::new(SessionManager::new(
            Arc::new(FixedDirectory::new(vec![])),
            store,
            Arc::new(EventHub::new()),
            PathBuf::from("/"),
            vec![],
        ))
    }

    #[tokio::test]
    async fn emit_stores_persisted_kinds_and_only_publishes_ephemeral_ones() {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        let manager = manager(Arc::clone(&store));
        let id = SessionId::new("emit-test");
        let now = now_ms();
        store
            .insert_session(&SessionInfo {
                id: id.clone(),
                agent_id: AgentId::new("script"),
                title: "t".to_owned(),
                cwd: "/".to_owned(),
                state: SessionState::Idle,
                created_at_ms: now,
                updated_at_ms: now,
                project_id: None,
                archived_at_ms: None,
                forked_from: None,
                activity: None,
                agent_session_id: None,
                profile: None,
            })
            .expect("insert");
        manager.live_map().insert(
            id.clone(),
            Live {
                lock: Arc::new(Mutex::new(())),
                commands: None,
                caps: None,
                agent_session_id: None,
                turns: TurnTracker::default(),
                settling: false,
                generation: manager.next_generation(),
            },
        );
        let mut live = manager.hub().subscribe(None).live;

        let usage = ContextUsage { used: 1, size: 10, cost: None, last_turn: None };
        manager
            .emit(
                &id,
                vec![
                    SessionEventKind::StateChanged(SessionState::Idle),
                    SessionEventKind::UsageUpdated(usage),
                ],
            )
            .await
            .expect("emit");

        let stored = store.load_events(&id).expect("events");
        assert!(stored.iter().any(|k| matches!(k, SessionEventKind::StateChanged(SessionState::Idle))));
        assert!(!stored.iter().any(|k| matches!(k, SessionEventKind::UsageUpdated(_))));
        let mut published = Vec::new();
        while let Ok((_, envelope)) = live.try_recv() {
            if let crate::hub::Envelope::Session(event) = envelope {
                published.push(event.kind);
            }
        }
        assert!(published.iter().any(|k| matches!(k, SessionEventKind::UsageUpdated(_))));
        assert!(published.iter().any(|k| matches!(k, SessionEventKind::StateChanged(SessionState::Idle))));
    }

    #[tokio::test]
    async fn emit_on_unknown_session_is_not_found() {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        let manager = manager(store);
        let err =
            manager.emit(&SessionId::new("nope"), vec![SessionEventKind::Closed]).await.expect_err("unknown");
        assert_eq!(err.0.code, ErrorCode::NotFound);
    }
}
