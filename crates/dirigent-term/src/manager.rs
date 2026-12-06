//! Session manager: owns the running terminals and enforces ownership, limits and lifetimes.
//!
//! Every lookup takes the caller's [`SessionId`] and checks it against the terminal's owner. A terminal of another
//! session is reported as [`TermError::NotFound`], the same as a missing one, so a caller cannot learn that it exists.
//!
//! The registry lock is never held across an `await`. Async operations copy the command sender out of the registry,
//! release the lock, and then talk to the actor.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dirigent_types::{
    ProjectId, SessionId, TermFrame, TermSize, TermSnapshot, TerminalEvent, TerminalId, TerminalInfo,
    TerminalState,
};
use rustix::io::Errno;
use rustix::process::{Pid, Signal};
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::cwd::resolve_cwd;
use crate::emulator::{Emulator, GridPoint};
use crate::error::TermError;
use crate::limits::{IDLE_GRACE, MAX_LIVE_NO_CLIENT, MAX_PER_SESSION, MAX_TOTAL, check_create_with};
use crate::scrub::ScrubRegistry;
use crate::session::{ActorHandle, Command, TerminalActor, lock};
use crate::spawn::{SpawnSpec, spawn_pty};

/// Capacity of the broadcast channel of one terminal. A receiver that falls further behind gets `Lagged`.
const EVENT_QUEUE: usize = 256;
/// Raw output chunks queued per subscriber before it lags (one chunk is at most one PTY read, 16 KiB).
const RAW_QUEUE: usize = 256;
/// Receiver of the raw PTY output chunks of one terminal.
pub type RawReceiver = broadcast::Receiver<Arc<[u8]>>;
/// Size used when a request does not give one.
const DEFAULT_SIZE: TermSize = TermSize { cols: 80, rows: 24 };
/// Largest number of columns or rows of a terminal.
const MAX_DIM: u16 = 500;
/// Time `shutdown_all` gives the terminals to exit after `SIGHUP`, before it sends `SIGKILL`.
const SHUTDOWN_HUP_WAIT: Duration = Duration::from_secs(2);
/// Time `shutdown_all` gives the terminals to exit after `SIGKILL`, and each actor to finish.
const SHUTDOWN_KILL_WAIT: Duration = Duration::from_secs(1);
/// Interval of the exit polls of `shutdown_all`.
const SHUTDOWN_POLL: Duration = Duration::from_millis(20);

/// Identifies one client (for example a browser tab) attached to a terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClientId(pub u64);

/// Limits and timings of the manager. The defaults are decision D13 of the design.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ManagerConfig {
    /// Scrollback lines kept per terminal.
    pub scrollback: u32,
    /// Terminals one session may hold.
    pub max_per_session: usize,
    /// Terminals the server may hold.
    pub max_total: usize,
    /// How long an exited terminal with no client is kept before it is reaped.
    pub idle_grace: Duration,
    /// How long a live terminal with no client is kept before it is closed.
    pub max_live_without_client: Duration,
}

impl Default for ManagerConfig {
    fn default() -> Self {
        Self {
            scrollback: 10_000,
            max_per_session: MAX_PER_SESSION,
            max_total: MAX_TOTAL,
            idle_grace: IDLE_GRACE,
            max_live_without_client: MAX_LIVE_NO_CLIENT,
        }
    }
}

/// What to start for a new terminal. The server decides the program and its arguments; this crate never reads settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateRequest {
    /// Session that owns the terminal.
    pub session: SessionId,
    /// Project whose folder the terminal starts in, if any.
    pub project: Option<ProjectId>,
    /// Root the working directory must stay inside.
    pub root: PathBuf,
    /// Working directory relative to `root`.
    pub cwd_rel: PathBuf,
    /// Program to run, executed directly.
    pub program: String,
    /// Arguments after the program.
    pub args: Vec<String>,
    /// Whether the program runs inside the project's sandbox. Recorded in the metadata only.
    pub sandbox: bool,
    /// Label shown in the tab.
    pub title: String,
    /// Initial size; `None` uses 80x24. Both values are clamped to 1..=500.
    pub size: Option<TermSize>,
}

/// One live terminal in the registry.
struct Entry {
    /// Static metadata. State, exit code and size are read from the actor's shared state.
    info: TerminalInfo,
    /// Clients attached to the terminal.
    clients: HashSet<ClientId>,
    /// When the terminal last had no client attached (creation counts). Used by [`TerminalManager::reap`].
    idle_since: Instant,
    /// Frames sender of the broadcast channel; the actor holds a clone.
    frames: broadcast::Sender<TerminalEvent>,
    /// Command channel, join handle and shared state of the actor.
    actor: ActorHandle,
    /// Process group of the child, signalled by [`TerminalManager::shutdown_all`].
    group: Pid,
}

/// Owns every terminal of the server. Share it behind an `Arc`.
pub struct TerminalManager {
    cfg: ManagerConfig,
    scrub: ScrubRegistry,
    next_id: AtomicU64,
    entries: Mutex<BTreeMap<TerminalId, Entry>>,
}

impl TerminalManager {
    /// Creates an empty manager with the given limits.
    #[must_use]
    pub fn new(cfg: ManagerConfig) -> Self {
        Self {
            cfg,
            scrub: ScrubRegistry::new(),
            next_id: AtomicU64::new(1),
            entries: Mutex::new(BTreeMap::new()),
        }
    }

    /// Starts a terminal for `req` and returns its metadata.
    ///
    /// # Errors
    /// - [`TermError::Limit`] with `"per session"` or `"total"` when a limit is reached.
    /// - [`TermError::CwdOutsideRoot`] or [`TermError::CwdNotFound`] for a bad working directory.
    /// - [`TermError::Spawn`] when the program cannot be started.
    pub fn create(&self, req: CreateRequest) -> Result<TerminalInfo, TermError> {
        self.create_tapped(req, &[]).map(|(info, _)| info)
    }

    /// Like [`Self::create`], and also returns a receiver of the raw output chunks of the child. The receiver is made
    /// before the actor starts, so the first bytes of the child are not missed. Unlike [`Self::attach`] it does not
    /// count as an attached client; a receiver that falls more than [`RAW_QUEUE`] chunks behind lags.
    /// `extra_env` is added to the scrubbed environment (secret-looking keys are still dropped).
    ///
    /// # Errors
    /// The same as [`Self::create`].
    pub fn create_tapped(
        &self,
        req: CreateRequest,
        extra_env: &[(String, String)],
    ) -> Result<(TerminalInfo, RawReceiver), TermError> {
        let CreateRequest { session, project, root, cwd_rel, program, args, sandbox, title, size } = req;
        let size = clamp_size(size.unwrap_or(DEFAULT_SIZE));
        let cwd = resolve_cwd(&root, &cwd_rel)?;
        let mut host: Vec<(String, String)> = std::env::vars_os()
            .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
            .collect();
        if sandbox {
            // A sandboxed terminal's HOME is the project root, never the server's home.
            host.retain(|(key, _)| key != "HOME");
            host.push(("HOME".to_owned(), root.to_string_lossy().into_owned()));
        }
        let env = self.scrub.scrub_env(&host, extra_env);

        // Limits are checked and the slot is taken under one lock, so two creates cannot both pass the check.
        let mut map = self.lock_map();
        let in_session = map.values().filter(|entry| entry.info.session == session).count();
        check_create_with(in_session, map.len(), self.cfg.max_per_session, self.cfg.max_total)?;
        let child = spawn_pty(&SpawnSpec { program, args, cwd, env, size })?;
        let group = i32::try_from(child.pid())
            .ok()
            .and_then(Pid::from_raw)
            .ok_or_else(|| TermError::Spawn("child pid is not a valid process id".to_owned()))?;

        let id = TerminalId::new(format!("t{:016x}", self.next_id.fetch_add(1, Ordering::Relaxed)));
        // P2 does not apply RLIMIT_NOFILE / RLIMIT_NPROC: it needs an unsafe pre_exec (design open question 3).
        tracing::warn!(terminal = %id.as_str(), reason = "rlimit not applied: unsafe pre_exec", "terminal limits");
        let (frames, _) = broadcast::channel(EVENT_QUEUE);
        let (raw, tap) = broadcast::channel(RAW_QUEUE);
        let emulator = Emulator::new(size, self.cfg.scrollback);
        let actor = TerminalActor::spawn(id.clone(), child, emulator, frames.clone(), raw);
        let info = TerminalInfo {
            id: id.clone(),
            session,
            project,
            title,
            cwd_rel: cwd_rel.to_string_lossy().into_owned(),
            cols: size.cols,
            rows: size.rows,
            state: TerminalState::Running,
            exit_code: None,
            sandbox,
            created_at_ms: now_ms(),
        };
        let entry = Entry { info, clients: HashSet::new(), idle_since: Instant::now(), frames, actor, group };
        let created = live_info(&entry);
        map.insert(id, entry);
        Ok((created, tap))
    }
    /// Terminals of `session`, sorted by id. Terminals of other sessions are not listed.
    #[must_use]
    pub fn list(&self, session: &SessionId) -> Vec<TerminalInfo> {
        self.lock_map().values().filter(|entry| &entry.info.session == session).map(live_info).collect()
    }

    /// Metadata of one terminal of `session`.
    ///
    /// # Errors
    /// Returns [`TermError::NotFound`] when the terminal does not exist or belongs to another session.
    pub fn info(&self, session: &SessionId, id: &TerminalId) -> Result<TerminalInfo, TermError> {
        self.with_entry(session, id, live_info)
    }

    /// Writes `data` to the terminal input. The caller checks the size limit.
    ///
    /// # Errors
    /// [`TermError::NotFound`] for an unknown or foreign terminal, [`TermError::NotRunning`] when the actor is gone,
    /// [`TermError::Io`] when the PTY write fails.
    pub async fn write(&self, session: &SessionId, id: &TerminalId, data: &[u8]) -> Result<(), TermError> {
        let cmd = self.sender(session, id)?;
        let (reply, rx) = oneshot::channel();
        cmd.send(Command::Write { data: data.to_vec(), reply }).await.map_err(|_| TermError::NotRunning)?;
        rx.await.map_err(|_| TermError::NotRunning)?
    }

    /// Changes the size of the terminal. Both values are clamped to 1..=500.
    ///
    /// # Errors
    /// Same as [`Self::write`].
    pub async fn resize(
        &self,
        session: &SessionId,
        id: &TerminalId,
        size: TermSize,
    ) -> Result<(), TermError> {
        let cmd = self.sender(session, id)?;
        let (reply, rx) = oneshot::channel();
        let size = clamp_size(size);
        cmd.send(Command::Resize { size, reply }).await.map_err(|_| TermError::NotRunning)?;
        rx.await.map_err(|_| TermError::NotRunning)?
    }

    /// Full visible screen of the terminal at the current sequence number.
    ///
    /// # Errors
    /// Same as [`Self::write`].
    pub async fn snapshot(&self, session: &SessionId, id: &TerminalId) -> Result<TermSnapshot, TermError> {
        let cmd = self.sender(session, id)?;
        let (reply, rx) = oneshot::channel();
        cmd.send(Command::Snapshot { reply }).await.map_err(|_| TermError::NotRunning)?;
        rx.await.map_err(|_| TermError::NotRunning)
    }

    /// Plain text between two cells of the screen, at most [`crate::session::MAX_EXTRACT_BYTES`] bytes.
    ///
    /// # Errors
    /// Same as [`Self::write`].
    pub async fn extract_text(
        &self,
        session: &SessionId,
        id: &TerminalId,
        from: GridPoint,
        to: GridPoint,
    ) -> Result<String, TermError> {
        let cmd = self.sender(session, id)?;
        let (reply, rx) = oneshot::channel();
        cmd.send(Command::Extract { from, to, reply }).await.map_err(|_| TermError::NotRunning)?;
        rx.await.map_err(|_| TermError::NotRunning)
    }

    /// Frames with `seq` greater than the given one, or `None` when that point was evicted from the ring. The caller
    /// then sends a snapshot.
    ///
    /// # Errors
    /// [`TermError::NotFound`] for an unknown or foreign terminal.
    pub fn frames_since(
        &self,
        session: &SessionId,
        id: &TerminalId,
        seq: u64,
    ) -> Result<Option<Vec<TermFrame>>, TermError> {
        self.with_entry(session, id, |entry| lock(&entry.actor.shared).ring.since(seq))
    }

    /// Subscribes `client` to the events of the terminal. Returns the receiver; the client stays attached until
    /// [`Self::detach`].
    ///
    /// # Errors
    /// [`TermError::NotFound`] for an unknown or foreign terminal.
    pub fn attach(
        &self,
        session: &SessionId,
        id: &TerminalId,
        client: ClientId,
    ) -> Result<broadcast::Receiver<TerminalEvent>, TermError> {
        self.with_entry_mut(session, id, |entry| {
            entry.clients.insert(client);
            entry.frames.subscribe()
        })
    }

    /// Sends `sig` to the process group of one terminal of `session`. The terminal stays open; the caller decides
    /// when to close it. A group that is already gone is not an error.
    ///
    /// # Errors
    /// [`TermError::NotFound`] for an unknown or foreign terminal.
    pub fn send_signal(&self, session: &SessionId, id: &TerminalId, sig: Signal) -> Result<(), TermError> {
        self.with_entry(session, id, |entry| signal_group(entry.group, sig))
    }

    /// Marks `client` as detached. Detaching never stops the terminal.
    ///
    /// # Errors
    /// [`TermError::NotFound`] for an unknown or foreign terminal.
    pub fn detach(&self, session: &SessionId, id: &TerminalId, client: ClientId) -> Result<(), TermError> {
        self.with_entry_mut(session, id, |entry| {
            entry.clients.remove(&client);
            if entry.clients.is_empty() {
                entry.idle_since = Instant::now();
            }
        })
    }

    /// Reaps terminals as of `now` (a clock the caller supplies, so tests can move it).
    ///
    /// An exited terminal with no client attached for [`ManagerConfig::idle_grace`] is closed. A live terminal with no
    /// client for [`ManagerConfig::max_live_without_client`] is closed with a `tracing` line stating the reason; its
    /// subscribers get `Closed`. Returns the ids closed.
    pub async fn reap(&self, now: Instant) -> Vec<TerminalId> {
        let mut doomed: Vec<(TerminalId, Entry, &'static str)> = Vec::new();
        {
            let mut map = self.lock_map();
            let ids: Vec<(TerminalId, &'static str)> = map
                .iter()
                .filter(|(_, entry)| entry.clients.is_empty())
                .filter_map(|(id, entry)| {
                    let idle = now.saturating_duration_since(entry.idle_since);
                    match lock(&entry.actor.shared).state {
                        TerminalState::Exited if idle >= self.cfg.idle_grace => {
                            Some((id.clone(), "exited and idle"))
                        }
                        TerminalState::Running if idle >= self.cfg.max_live_without_client => {
                            Some((id.clone(), "no client for 24 h"))
                        }
                        _ => None,
                    }
                })
                .collect();
            for (id, reason) in ids {
                if let Some(entry) = map.remove(&id) {
                    doomed.push((id, entry, reason));
                }
            }
        }
        let mut closed = Vec::with_capacity(doomed.len());
        for (id, entry, reason) in doomed {
            tracing::info!(terminal = %id.as_str(), reason, "terminal reaped");
            let ActorHandle { cmd, join, .. } = entry.actor;
            drop(cmd);
            let _ = join.await;
            closed.push(id);
        }
        closed
    }

    /// Closes the terminal: removes it, drops the command channel so the actor runs its teardown (SIGHUP, then
    /// SIGKILL to the process group), and returns once the actor has finished.
    ///
    /// # Errors
    /// [`TermError::NotFound`] for an unknown or foreign terminal.
    pub async fn close(&self, session: &SessionId, id: &TerminalId) -> Result<(), TermError> {
        let entry = {
            let mut map = self.lock_map();
            match map.get(id) {
                Some(entry) if &entry.info.session == session => {}
                _ => return Err(TermError::NotFound),
            }
            map.remove(id).ok_or(TermError::NotFound)?
        };
        let ActorHandle { cmd, join, .. } = entry.actor;
        drop(cmd);
        // A panicked actor has no further work to wait for; the join error is not an operation error.
        let _ = join.await;
        Ok(())
    }

    /// Stops every terminal of the server: `SIGHUP` to each process group, up to 2 s for the children to exit, then
    /// `SIGKILL` to the groups still running, and a bounded wait for each actor. Idempotent: a second call finds no
    /// terminal and returns at once. The actors are only closed after the signals, so their own teardown is not the
    /// one that stops the children.
    pub async fn shutdown_all(&self) {
        let entries: Vec<Entry> = {
            let mut map = self.lock_map();
            std::mem::take(&mut *map).into_values().collect()
        };
        for entry in &entries {
            signal_group(entry.group, Signal::HUP);
        }
        wait_all_stopped(&entries, SHUTDOWN_HUP_WAIT).await;
        for entry in &entries {
            if lock(&entry.actor.shared).state == TerminalState::Running {
                signal_group(entry.group, Signal::KILL);
            }
        }
        wait_all_stopped(&entries, SHUTDOWN_KILL_WAIT).await;
        for entry in entries {
            let ActorHandle { cmd, join, .. } = entry.actor;
            drop(cmd);
            let _ = tokio::time::timeout(SHUTDOWN_KILL_WAIT, join).await;
        }
    }

    /// Locks the registry; a poisoned lock still yields the data.
    fn lock_map(&self) -> MutexGuard<'_, BTreeMap<TerminalId, Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `f` on the terminal if `session` owns it, otherwise returns [`TermError::NotFound`].
    fn with_entry<T>(
        &self,
        session: &SessionId,
        id: &TerminalId,
        f: impl FnOnce(&Entry) -> T,
    ) -> Result<T, TermError> {
        match self.lock_map().get(id) {
            Some(entry) if &entry.info.session == session => Ok(f(entry)),
            _ => Err(TermError::NotFound),
        }
    }

    /// Like [`Self::with_entry`], with mutable access.
    fn with_entry_mut<T>(
        &self,
        session: &SessionId,
        id: &TerminalId,
        f: impl FnOnce(&mut Entry) -> T,
    ) -> Result<T, TermError> {
        match self.lock_map().get_mut(id) {
            Some(entry) if &entry.info.session == session => Ok(f(entry)),
            _ => Err(TermError::NotFound),
        }
    }

    /// Copies the command sender of an owned terminal, so the lock is not held while awaiting the actor.
    fn sender(&self, session: &SessionId, id: &TerminalId) -> Result<mpsc::Sender<Command>, TermError> {
        self.with_entry(session, id, |entry| entry.actor.cmd.clone())
    }
}

/// Sends `sig` to a process group. A group that is already gone is not an error.
fn signal_group(group: Pid, sig: Signal) {
    if let Err(e) = rustix::process::kill_process_group(group, sig)
        && e != Errno::SRCH
    {
        tracing::debug!(error = %e, "signal of a terminal process group failed");
    }
}

/// Polls until no terminal in `entries` is running any more, or `limit` elapses.
async fn wait_all_stopped(entries: &[Entry], limit: Duration) {
    let deadline = Instant::now() + limit;
    loop {
        let all_stopped =
            entries.iter().all(|entry| lock(&entry.actor.shared).state != TerminalState::Running);
        if all_stopped || Instant::now() >= deadline {
            return;
        }
        tokio::time::sleep(SHUTDOWN_POLL).await;
    }
}

/// Metadata with the state, exit code and size read from the actor.
fn live_info(entry: &Entry) -> TerminalInfo {
    let shared = lock(&entry.actor.shared);
    let mut info = entry.info.clone();
    info.state = shared.state;
    info.exit_code = shared.exit_code;
    info.cols = shared.size.cols;
    info.rows = shared.size.rows;
    info
}

/// Clamps both dimensions to 1..=500.
fn clamp_size(size: TermSize) -> TermSize {
    TermSize { cols: size.cols.clamp(1, MAX_DIM), rows: size.rows.clamp(1, MAX_DIM) }
}

/// Milliseconds since the Unix epoch, or 0 when the clock is before it.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}
