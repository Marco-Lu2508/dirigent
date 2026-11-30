//! The history service: one worker thread that keeps the catalog and the full-text index in step with the
//! agents' own session stores, and the read methods the server calls (list, search, load, status).
//!
//! Only the worker writes. It reacts to file-change notifications (debounced), to explicit refreshes, to
//! sessions Dirigent drove itself, and to two timers: a full rescan as a safety net for missed notifications, and
//! a shorter one for stores that cannot be watched. Reads run on the caller's thread and never wait for the
//! worker. Every method blocks; the server calls them through `spawn_blocking`.

mod dirigent;
mod indexing;
mod notifier;
mod sql;
mod status;
mod watch;
mod worker;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use dirigent_types::{AgentId, Transcript};

use crate::catalog::{CatalogEntry, HistoryCatalog, ListCursor};
use crate::error::HistoryError;
use crate::index::{HistoryIndex, IndexHit, SearchFilter, SearchQuery};
use crate::meta::{SessionKey, SessionMeta};
use crate::registry::SourceRegistry;
use crate::source::LoadedSession;
pub use status::{ServicePhase, ServiceStatus};

/// How the service behaves. [`HistoryConfig::new`] gives the production values; tests shorten the intervals.
#[derive(Debug, Clone)]
pub struct HistoryConfig {
    /// Where the catalog (`history.sqlite3`) and the index (`tantivy/`) live: `<data dir>/index`.
    pub dir: PathBuf,
    /// How long file-change notifications are collected before they are acted on (500 ms).
    pub debounce: Duration,
    /// Full rescan of every store, in case a notification was missed (10 minutes).
    pub rescan_every: Duration,
    /// Rescan of the stores that cannot be watched, and the retry of watching them (60 seconds).
    pub poll_every: Duration,
    /// Threads that read changed sessions for the index (4).
    pub load_threads: usize,
    /// Commit the index after this many sessions (500)...
    pub commit_every: usize,
    /// ... or after this long, so results appear early during a large first index (2 seconds).
    pub commit_interval: Duration,
    /// The shortest time between two calls of the change callback (1 second); changes in between are
    /// collected into one call.
    pub notify_interval: Duration,
}

impl HistoryConfig {
    /// The production configuration with the data in `dir`.
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            debounce: Duration::from_millis(500),
            rescan_every: Duration::from_secs(600),
            poll_every: Duration::from_secs(60),
            load_threads: 4,
            commit_every: 500,
            commit_interval: Duration::from_secs(2),
            notify_interval: Duration::from_secs(1),
        }
    }
}

/// One page of [`HistoryService::list`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListPage {
    /// The sessions, newest first.
    pub entries: Vec<CatalogEntry>,
    /// Pass it as `after` to get the next page; `None` on the last page.
    pub next: Option<ListCursor>,
}

/// A search hit joined with what the catalog knows about its session.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchResult {
    /// The best match of the session.
    pub hit: IndexHit,
    /// The session's catalog record.
    pub entry: CatalogEntry,
}

/// Called with the new revision after the visible data changed.
pub(crate) type Callback = Arc<dyn Fn(u64) + Send + Sync>;

/// What the worker is asked to do.
pub(crate) enum Job {
    Paths(Vec<PathBuf>),
    Refresh(Option<AgentId>),
    Dirigent { meta: Box<SessionMeta>, transcript: Box<Transcript>, dirigent_session: String },
    Stop,
}

/// Everything the worker and the callers share.
pub(crate) struct Core {
    pub(crate) config: HistoryConfig,
    pub(crate) catalog: HistoryCatalog,
    pub(crate) catalog_file: PathBuf,
    pub(crate) index: HistoryIndex,
    pub(crate) registry: SourceRegistry,
    pub(crate) shared: status::Shared,
    pub(crate) stopping: AtomicBool,
    callback: Mutex<Option<Callback>>,
}

impl Core {
    pub(crate) fn callback(&self) -> Option<Callback> {
        self.callback.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub(crate) fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::Relaxed)
    }

    /// Queues `job` for the worker; counted, so that waiting for idle covers it.
    pub(crate) fn submit(&self, tx: &Sender<Job>, job: Job) {
        self.shared.job_queued();
        if tx.send(job).is_err() {
            self.shared.job_dropped();
        }
    }
}

/// The history of every agent: list, search and load, kept current by a worker thread.
pub struct HistoryService {
    core: Arc<Core>,
    tx: Sender<Job>,
    worker: Option<JoinHandle<()>>,
}

impl HistoryService {
    /// Opens (or creates) the catalog and the index in `config.dir` and starts the worker, which first looks
    /// for changes since the last run (a restart over unchanged stores reads no session), then watches.
    pub fn start(config: HistoryConfig, registry: SourceRegistry) -> Result<Self, HistoryError> {
        let catalog_file = config.dir.join("history.sqlite3");
        let catalog = HistoryCatalog::open(&catalog_file)?;
        let index = HistoryIndex::open(&config.dir.join("tantivy"))?;
        catalog.bind_index(index.id())?;
        for agent in registry.agent_ids() {
            if let Some(source) = registry.get(&agent) {
                catalog.check_format_version(&agent, source.format_version())?;
            }
        }
        let core = Arc::new(Core {
            config,
            catalog,
            catalog_file,
            index,
            registry,
            shared: status::Shared::new(),
            stopping: AtomicBool::new(false),
            callback: Mutex::new(None),
        });
        let (tx, rx) = channel();
        core.submit(&tx, Job::Refresh(None));
        let worker = worker::spawn(Arc::clone(&core), rx, tx.clone())
            .map_err(|err| HistoryError::io(&core.config.dir, err))?;
        Ok(Self { core, tx, worker: Some(worker) })
    }

    /// Registers the function that learns about changes: it gets the new revision, at most once per
    /// [`HistoryConfig::notify_interval`], after the change is searchable. It runs on the worker thread, so it
    /// must return quickly. A second registration replaces the first.
    pub fn on_change(&self, notify: Box<dyn Fn(u64) + Send + Sync>) {
        *self.core.callback.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::from(notify));
    }

    /// Sessions matching `filter`, newest first, at most `limit` (1 to 500) after the one `after` names.
    pub fn list(
        &self,
        filter: &SearchFilter,
        after: Option<&ListCursor>,
        limit: usize,
    ) -> Result<ListPage, HistoryError> {
        let (entries, next) = self.core.catalog.list(filter, after, limit)?;
        Ok(ListPage { entries, next })
    }

    /// Full-text search; each hit is joined with its session's catalog record. Hits whose session left the
    /// catalog (the index lags behind by one batch) are left out.
    pub fn search(&self, query: &SearchQuery) -> Result<Vec<SearchResult>, HistoryError> {
        let hits = self.core.index.search(query)?;
        let keys: Vec<SessionKey> = hits.iter().map(|hit| hit.key.clone()).collect();
        let mut entries = self.core.catalog.get_many(&keys)?;
        Ok(hits
            .into_iter()
            .filter_map(|hit| {
                let at = entries.iter().position(|entry| entry.meta.key == hit.key)?;
                Some(SearchResult { entry: entries.swap_remove(at), hit })
            })
            .collect())
    }

    /// Reads one session's transcript live from the agent's own store. Sessions only Dirigent knows (fed through
    /// [`Self::upsert_dirigent`]) have no store to read: they fail with `NotFound`.
    pub fn load(&self, key: &SessionKey) -> Result<LoadedSession, HistoryError> {
        let entry = self
            .core
            .catalog
            .get_many(std::slice::from_ref(key))?
            .pop()
            .ok_or_else(|| HistoryError::NotFound(key.to_string()))?;
        if dirigent::is_dirigent_location(&entry.meta.location) {
            return Err(HistoryError::NotFound(key.to_string()));
        }
        self.core.registry.load(&key.agent_id, &entry.meta.location)
    }

    /// What the service is doing and how much it holds.
    #[must_use]
    pub fn status(&self) -> ServiceStatus {
        let revision = self.core.catalog.revision().unwrap_or(0);
        self.core.shared.snapshot(&self.core.catalog_file, revision)
    }

    /// Blocks until the worker has no queued work and nothing pending; `false` when `timeout` passed first.
    /// Notifications still inside the watcher's debounce window are not queued yet and are not waited for.
    #[must_use]
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        self.core.shared.wait_idle(timeout)
    }

    /// Asks for a rescan of one agent's store, or of every store, without waiting for it.
    pub fn refresh(&self, agent: Option<AgentId>) {
        self.core.submit(&self.tx, Job::Refresh(agent));
    }

    /// Records a session Dirigent drove. When the agent's own store has a session with the same key, that
    /// record stays (it is richer) and only the link to `dirigent_session` is added; otherwise the session is
    /// listed and searchable from `transcript`, with `dirigent_session` set.
    pub fn upsert_dirigent(&self, meta: SessionMeta, transcript: Transcript, dirigent_session: String) {
        let job = Job::Dirigent { meta: Box::new(meta), transcript: Box::new(transcript), dirigent_session };
        self.core.submit(&self.tx, job);
    }

    /// Finishes the batch the worker is on (sessions it already read are indexed and kept) and joins it.
    pub fn stop(self) {
        drop(self);
    }
}

impl Drop for HistoryService {
    fn drop(&mut self) {
        self.core.stopping.store(true, Ordering::Relaxed);
        // The worker may have exited already; the stop request then has nobody to reach.
        drop(self.tx.send(Job::Stop));
        if let Some(worker) = self.worker.take() {
            drop(worker.join());
        }
    }
}
