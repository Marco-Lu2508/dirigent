//! The path index of one workspace root. It is built on a blocking thread, swapped in whole and read by snapshot,
//! so a reader never sees a half-built index.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use dirigent_files::WorkspaceRoot;
use dirigent_types::WorkspacePath;

use crate::error::IndexError;
use crate::walk;

/// One indexed file. `path` is relative to the root, `/`-separated, never absolute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    /// Path relative to the workspace root.
    pub path: Box<str>,
    /// Byte offset of the file name inside `path` (0 when the file sits in the root).
    pub basename: u32,
    /// Size on disk in bytes at build time.
    pub size: u64,
    /// True when the extension names a binary format; content search skips such files.
    pub binary: bool,
}

impl IndexEntry {
    /// The file name: `path` after the basename offset.
    #[must_use]
    pub fn name(&self) -> &str {
        self.path.get(self.basename as usize..).unwrap_or("")
    }
}

/// The files of one root, sorted by path, and the paths the walk skipped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PathIndex {
    entries: Vec<IndexEntry>,
    skipped: HashSet<Box<str>>,
}

impl PathIndex {
    /// All indexed files, sorted by path.
    #[must_use]
    pub fn entries(&self) -> &[IndexEntry] {
        &self.entries
    }

    /// Number of indexed files.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// `true` when no file is indexed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The indexed files that are not binary, in path order.
    pub fn iter_text(&self) -> impl Iterator<Item = &IndexEntry> {
        self.entries.iter().filter(|e| !e.binary)
    }

    /// `true` when `path` was skipped by the walk (ignore rules or hidden name), itself or through an ancestor.
    #[must_use]
    pub fn ignored(&self, path: &str) -> bool {
        walk::covered(path, &self.skipped)
    }
}

/// Counts of an index and its build state, as the status request reports them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexStatus {
    /// Number of indexed files in the visible index.
    pub files: u64,
    /// True while a rebuild is running.
    pub building: bool,
    /// Wall-clock time of the last completed swap, in milliseconds since the Unix epoch; 0 before the first.
    pub built_at_ms: u64,
}

/// Builds the index of `root` with a walk on a blocking thread.
///
/// # Errors
///
/// Returns [`IndexError::Join`] when the blocking task panicked or was cancelled.
pub async fn build(root: &WorkspaceRoot) -> Result<PathIndex, IndexError> {
    let root = root.clone();
    tokio::task::spawn_blocking(move || build_blocking(&root)).await.map_err(|_| IndexError::Join)
}

/// Builds the index of `root` on the calling thread. Used by benchmarks and by [`build`].
#[must_use]
pub fn build_blocking(root: &WorkspaceRoot) -> PathIndex {
    let walked = walk::walk(root.path());
    if walked.errors > 0 {
        tracing::debug!(count = walked.errors, "path index skipped entries that could not be read");
    }
    let mut entries: Vec<IndexEntry> = walked
        .files
        .into_iter()
        .map(|found| {
            let basename = found.path.rfind('/').map_or(0, |i| i + 1);
            IndexEntry {
                basename: u32::try_from(basename).unwrap_or(0),
                path: found.path.into_boxed_str(),
                size: found.size,
                binary: found.binary,
            }
        })
        .collect();
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    PathIndex { entries, skipped: walked.skipped }
}

/// The state shared by a handle, its rebuilds and its watcher.
pub(crate) struct Shared {
    pub(crate) root: WorkspaceRoot,
    pub(crate) current: RwLock<Arc<PathIndex>>,
    pub(crate) building: AtomicBool,
    pub(crate) built_at_ms: AtomicU64,
    /// Set by a relevant file event; cleared when a rebuild starts.
    pub(crate) stale: AtomicBool,
    /// When the last rebuild started; rebuilds triggered by events are at least two seconds apart.
    pub(crate) last_start: Mutex<Option<Instant>>,
    /// Set while a deferred rebuild is scheduled, so a burst of events schedules one.
    pub(crate) pending: AtomicBool,
    pub(crate) watcher: Mutex<Option<crate::watch::WatchHandle>>,
    #[cfg(feature = "testkit")]
    pub(crate) gate: Mutex<Option<Arc<std::sync::Barrier>>>,
}

/// Owns the path index of one root: reads by snapshot, rebuilds in the background, and watches the root.
#[derive(Clone)]
pub struct IndexHandle {
    pub(crate) shared: Arc<Shared>,
}

impl IndexHandle {
    /// A handle with an empty index. Call [`IndexHandle::rebuild`] to fill it and [`IndexHandle::watch`] to keep it
    /// current.
    #[must_use]
    pub fn open(root: WorkspaceRoot) -> Self {
        let shared = Shared {
            root,
            current: RwLock::new(Arc::new(PathIndex::default())),
            building: AtomicBool::new(false),
            built_at_ms: AtomicU64::new(0),
            stale: AtomicBool::new(false),
            last_start: Mutex::new(None),
            pending: AtomicBool::new(false),
            watcher: Mutex::new(None),
            #[cfg(feature = "testkit")]
            gate: Mutex::new(None),
        };
        Self { shared: Arc::new(shared) }
    }

    /// The root this handle indexes.
    #[must_use]
    pub fn root(&self) -> &WorkspaceRoot {
        &self.shared.root
    }

    /// Starts a rebuild in the background. Readers keep the old index until the new one is swapped in.
    ///
    /// Returns `false` when a rebuild is already running (nothing is started). Must be called inside a tokio runtime.
    #[must_use]
    pub fn rebuild(&self) -> bool {
        rebuild_shared(&self.shared)
    }

    /// The index as it is now. A snapshot stays valid and unchanged after later rebuilds.
    #[must_use]
    pub fn snapshot(&self) -> Arc<PathIndex> {
        let guard = self.shared.current.read().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(&guard)
    }

    /// Counts and build state of the current index.
    #[must_use]
    pub fn status(&self) -> IndexStatus {
        let files = u64::try_from(self.snapshot().len()).unwrap_or(u64::MAX);
        IndexStatus {
            files,
            building: self.shared.building.load(Ordering::Acquire),
            built_at_ms: self.shared.built_at_ms.load(Ordering::Acquire),
        }
    }

    /// `true` when `path` was skipped by the walk: `.gitignore`/`.ignore` rules, hidden names or `.git`.
    #[must_use]
    pub fn ignored(&self, path: &WorkspacePath) -> bool {
        self.snapshot().ignored(path.as_str())
    }

    /// Starts the change watcher on the root. Events inside `.git/` are ignored; other events mark the index stale,
    /// and a stale index is rebuilt at most once per two seconds. Must be called inside a tokio runtime.
    ///
    /// # Errors
    ///
    /// Returns [`IndexError::Watch`] when the root cannot be watched.
    pub fn watch(&self) -> Result<(), IndexError> {
        let debouncer = crate::watch::start(&self.shared)?;
        if let Ok(mut slot) = self.shared.watcher.lock() {
            *slot = Some(debouncer);
        }
        Ok(())
    }

    /// Stops the change watcher, if one runs, and drops it. Returns `true` when a watcher was stopped.
    #[must_use]
    pub fn stop_watch(&self) -> bool {
        let taken = self.shared.watcher.lock().ok().and_then(|mut slot| slot.take());
        taken.is_some()
    }

    /// Test hook: the next rebuild waits on `gate` after its walk and before the swap.
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub fn set_build_gate(&self, gate: Arc<std::sync::Barrier>) {
        if let Ok(mut slot) = self.shared.gate.lock() {
            *slot = Some(gate);
        }
    }
}

/// Starts a rebuild of `shared` unless one is running. Returns whether a build was started.
pub(crate) fn rebuild_shared(shared: &Arc<Shared>) -> bool {
    if shared.building.swap(true, Ordering::AcqRel) {
        return false;
    }
    shared.stale.store(false, Ordering::Release);
    if let Ok(mut last) = shared.last_start.lock() {
        *last = Some(Instant::now());
    }
    let job = BuildJob(Arc::clone(shared));
    tokio::task::spawn_blocking(move || {
        let shared = &job.0;
        let index = Arc::new(build_blocking(&shared.root));
        pause(shared);
        if let Ok(mut current) = shared.current.write() {
            *current = index;
        }
        shared.built_at_ms.store(now_ms(), Ordering::Release);
    });
    true
}

/// Clears the building flag when the build ends, also when it panics.
struct BuildJob(Arc<Shared>);

impl Drop for BuildJob {
    fn drop(&mut self) {
        self.0.building.store(false, Ordering::Release);
    }
}

#[cfg(feature = "testkit")]
fn pause(shared: &Shared) {
    let gate = shared.gate.lock().ok().and_then(|slot| slot.clone());
    if let Some(barrier) = gate {
        barrier.wait();
    }
}

#[cfg(not(feature = "testkit"))]
fn pause(_shared: &Shared) {}

/// Milliseconds since the Unix epoch.
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}
