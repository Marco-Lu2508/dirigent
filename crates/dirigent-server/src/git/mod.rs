//! Git service of the server (P2): the git runner, the change watchers, the per-root write locks and the trusted
//! roots. Routes live in the `routes_*` modules and are merged by [`router`]; this file holds the shared state.

mod error;
pub mod guard;
mod hook;
mod message;
mod notify;
mod resolve;
mod routes_branch;
mod routes_ops;
mod routes_read;
mod routes_worktree;
mod routes_write;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::extract::{DefaultBodyLimit, State};
use axum::routing::post;
use dirigent_git::repo::Repo;
use dirigent_git::status::UntrackedMode;
use dirigent_git::watch::{GitChange, GitWatcher};
use dirigent_git::{GitError, GitRunner};
use dirigent_protocol::api::GitInfoResponse;
use dirigent_protocol::routes;
use dirigent_types::RepoStatus;
use tokio_util::sync::CancellationToken;

use crate::app::AppState;
use crate::error::HttpError;
use crate::hub::EventHub;

pub(crate) use hook::hook;

/// Most repositories watched at once; the least recently used watcher is dropped to make room.
const MAX_WATCHERS: usize = 8;
/// A watcher untouched for this long is dropped by the sweep.
const IDLE_WATCHER: Duration = Duration::from_mins(10);
/// How often the sweep looks for idle watchers.
const SWEEP_EVERY: Duration = Duration::from_secs(60);
/// Oldest git version the server accepts; the same minimum `dirigent-git` enforces.
const MIN_GIT: &str = "2.36";
/// Body limit of the git routes: a commit or a hunk patch can be large, but not unbounded.
const BODY_LIMIT: usize = 24 * 1024 * 1024;

/// The git service: one per server.
pub struct GitService {
    runner: Arc<GitRunner>,
    hub: Arc<EventHub>,
    me: Weak<GitService>,
    watchers: StdMutex<HashMap<PathBuf, WatcherSlot>>,
    revisions: StdMutex<HashMap<PathBuf, u64>>,
    pending: StdMutex<HashMap<PathBuf, GitChange>>,
    /// Per-root fingerprint of the risky configuration confirmed this run; revalidated before every write.
    trusted: StdMutex<HashMap<PathBuf, String>>,
    /// Running commit-message generations by id; filled by the commit-message routes (GIT24).
    #[allow(dead_code)]
    msg_runs: StdMutex<HashMap<String, CancellationToken>>,
    locks: StdMutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>,
}

/// One live watcher and when it was last used.
struct WatcherSlot {
    /// Keeps the watch alive; dropping the slot stops it.
    _watcher: GitWatcher,
    last_used: tokio::time::Instant,
}

impl GitService {
    /// Creates the service and starts its idle sweep. Must be called inside a tokio runtime.
    #[must_use]
    pub fn new(runner: Arc<GitRunner>, hub: Arc<EventHub>) -> Arc<Self> {
        let service = Arc::new_cyclic(|me| Self {
            runner,
            hub,
            me: me.clone(),
            watchers: StdMutex::new(HashMap::new()),
            revisions: StdMutex::new(HashMap::new()),
            pending: StdMutex::new(HashMap::new()),
            trusted: StdMutex::new(HashMap::new()),
            msg_runs: StdMutex::new(HashMap::new()),
            locks: StdMutex::new(HashMap::new()),
        });
        service.spawn_sweep();
        service
    }

    /// The runner every git call of the server goes through.
    #[must_use]
    pub fn runner(&self) -> &Arc<GitRunner> {
        &self.runner
    }

    /// The write lock of one canonical root. Write routes hold it for the whole call; reads do not take it.
    pub async fn lock(&self, root: &Path) -> tokio::sync::OwnedMutexGuard<()> {
        let slot = {
            let mut locks = relock(&self.locks);
            Arc::clone(
                locks.entry(root.to_path_buf()).or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
            )
        };
        slot.lock_owned().await
    }

    /// The revision of a root: how many coalesced change events it has published since the server started.
    #[must_use]
    pub fn revision(&self, root: &Path) -> u64 {
        relock(&self.revisions).get(root).copied().unwrap_or(0)
    }

    /// Whether the root's configuration was confirmed for this server run (at any fingerprint).
    #[must_use]
    pub fn is_trusted(&self, root: &Path) -> bool {
        relock(&self.trusted).contains_key(root)
    }

    /// The fingerprint of the risky configuration confirmed for `root` this run, if any. The trust gate
    /// compares it with the fingerprint of the configuration as it stands now before every write, so a
    /// configuration changed after the confirmation is refused again.
    #[must_use]
    pub fn trusted_fingerprint(&self, root: &Path) -> Option<String> {
        relock(&self.trusted).get(root).cloned()
    }

    /// Confirms the root's configuration with the given fingerprint for this server run. Not persisted:
    /// a restart asks again.
    pub fn trust(&self, root: PathBuf, fingerprint: String) {
        relock(&self.trusted).insert(root, fingerprint);
    }

    /// Roots that have a live watcher.
    #[must_use]
    pub fn watched_roots(&self) -> Vec<PathBuf> {
        relock(&self.watchers).keys().cloned().collect()
    }

    /// Number of live watchers.
    #[must_use]
    pub fn watcher_count(&self) -> usize {
        relock(&self.watchers).len()
    }

    /// Starts watching `root` (a canonical repository root) unless it is already watched. At most [`MAX_WATCHERS`]
    /// are kept; the least recently used one is dropped to make room.
    ///
    /// # Errors
    /// The error of [`GitWatcher::start`] when the watch cannot be started.
    pub async fn ensure_watcher(&self, root: &Path) -> Result<(), GitError> {
        if let Some(slot) = relock(&self.watchers).get_mut(root) {
            slot.last_used = tokio::time::Instant::now();
            return Ok(());
        }
        let me = self.me.clone();
        let handle = tokio::runtime::Handle::try_current().ok();
        let callback_root = root.to_path_buf();
        let path = root.to_path_buf();
        // Starting a watch runs `git rev-parse`, a blocking call: keep it off the async runtime.
        let watcher = tokio::task::spawn_blocking(move || {
            GitWatcher::start(&path, move |change| {
                let Some(service) = me.upgrade() else { return };
                let Some(handle) = handle.clone() else { return };
                let _entered = handle.enter();
                service.notify(&callback_root, change);
            })
        })
        .await
        .map_err(|err| GitError::Io(std::io::Error::other(err)))??;

        let mut watchers = relock(&self.watchers);
        if watchers.contains_key(root) {
            return Ok(());
        }
        if watchers.len() >= MAX_WATCHERS {
            let oldest = watchers.iter().min_by_key(|(_, slot)| slot.last_used).map(|(path, _)| path.clone());
            if let Some(oldest) = oldest {
                watchers.remove(&oldest);
            }
        }
        watchers.insert(
            root.to_path_buf(),
            WatcherSlot { _watcher: watcher, last_used: tokio::time::Instant::now() },
        );
        Ok(())
    }

    /// Drops the watchers that were not used for [`IDLE_WATCHER`].
    pub fn sweep_idle(&self) {
        let now = tokio::time::Instant::now();
        relock(&self.watchers).retain(|_, slot| now.duration_since(slot.last_used) < IDLE_WATCHER);
    }

    /// Runs [`GitService::sweep_idle`] every [`SWEEP_EVERY`] until the service is dropped.
    fn spawn_sweep(&self) {
        // Without a runtime (a synchronous caller of `AppState::new`) there is no sweep; the next app start has one.
        if tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        let me = self.me.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(SWEEP_EVERY);
            loop {
                tick.tick().await;
                let Some(service) = me.upgrade() else { return };
                service.sweep_idle();
            }
        });
    }
}

/// Locks a plain-data mutex. A poisoned lock still holds valid data.
fn relock<T>(mutex: &StdMutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The git routes: the info and trust routes here, the rest from the `routes_*` modules and the message module.
/// The sub-router carries its own body limit, so no other route is affected.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::GIT_INFO, post(info))
        .route(routes::GIT_TRUST, post(guard::trust))
        .merge(routes_read::router())
        .merge(routes_write::router())
        .merge(routes_branch::router())
        .merge(routes_worktree::router())
        .merge(routes_ops::router())
        .merge(message::router())
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
}

/// `POST /api/v1/git/info`: whether git is installed, its version and whether it is too old.
async fn info(State(state): State<AppState>) -> Json<GitInfoResponse> {
    let min_version = MIN_GIT.to_owned();
    let response = match dirigent_git::repo::git_version(state.git.runner()).await {
        Ok(version) => {
            GitInfoResponse { installed: true, version: Some(version.text), too_old: false, min_version }
        }
        Err(GitError::TooOld { found, .. }) => {
            GitInfoResponse { installed: true, version: Some(found), too_old: true, min_version }
        }
        Err(GitError::NotInstalled) => {
            GitInfoResponse { installed: false, version: None, too_old: false, min_version }
        }
        Err(_) => GitInfoResponse { installed: true, version: None, too_old: false, min_version },
    };
    Json(response)
}

/// Status of `repo` as the write routes answer it: the git status, the operation in progress and the revision.
#[allow(dead_code)] // first used by the write routes (GIT20)
pub(crate) async fn fresh_status(state: &AppState, repo: &Repo) -> Result<RepoStatus, HttpError> {
    let mut status = repo.status(UntrackedMode::Normal).await?;
    status.operation = repo.operation_state().await?;
    status.revision = state.git.revision(repo.root());
    Ok(status)
}
