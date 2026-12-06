//! The path indexes of the project roots: one index per registered root, created with its change watcher, dropped
//! with it, and capped so that many projects cannot hold unbounded memory or watch handles.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use dirigent_files::WorkspaceRoot;
use dirigent_search::IndexHandle;

/// Most indexes (and therefore change watchers) live at once. A creation beyond this drops the oldest index; its
/// next use creates and builds it again.
pub const MAX_LIVE_INDEXES: usize = 16;

/// Counters of an [`IndexMap`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IndexStats {
    /// Indexes created since the map was made, including those later evicted or removed.
    pub created: usize,
    /// Indexes the map holds now.
    pub live: usize,
    /// Change watchers running now.
    pub live_watchers: usize,
}

#[derive(Default)]
struct Inner {
    handles: HashMap<String, IndexHandle>,
    /// Identifiers in creation order; the front is evicted first. Kept in step with `handles`.
    order: VecDeque<String>,
}

/// One path index per project identifier, with its watcher.
#[derive(Default)]
pub struct IndexMap {
    inner: Mutex<Inner>,
    created: AtomicUsize,
    live_watchers: AtomicUsize,
}

impl IndexMap {
    /// The index of project `id`, created on `root` with its change watcher the first time it is asked for. Creating
    /// builds nothing. Concurrent callers get the same index. Must be called inside a tokio runtime.
    ///
    /// A watcher that cannot start is logged; the index still answers, without live updates.
    pub fn get_or_create(&self, id: &str, root: &WorkspaceRoot) -> IndexHandle {
        let mut inner = self.lock();
        if let Some(handle) = inner.handles.get(id) {
            return handle.clone();
        }
        while inner.handles.len() >= MAX_LIVE_INDEXES {
            let Some(old) = inner.order.pop_front() else {
                break;
            };
            if let Some(handle) = inner.handles.remove(&old) {
                self.release(&handle);
            }
        }
        let handle = IndexHandle::open(root.clone());
        self.created.fetch_add(1, Ordering::Relaxed);
        match handle.watch() {
            Ok(()) => {
                self.live_watchers.fetch_add(1, Ordering::Relaxed);
            }
            Err(err) => {
                tracing::warn!(target: "search", root = id, error = %err, "index watcher not started");
            }
        }
        inner.order.push_back(id.to_owned());
        inner.handles.insert(id.to_owned(), handle.clone());
        handle
    }

    /// Replaces the index of project `id` with a fresh one on `root` and starts its build in the background. Used
    /// when a project is registered (and again when its folder is registered anew), so the first search finds the
    /// build already running.
    pub fn replace(&self, id: &str, root: &WorkspaceRoot) {
        self.remove(id);
        let handle = self.get_or_create(id, root);
        let _started = handle.rebuild();
    }

    /// Drops the index of project `id` and stops its watcher. An unknown identifier is ignored. A search that still
    /// holds the handle keeps its snapshot; no new watch events reach it.
    pub fn remove(&self, id: &str) {
        let mut inner = self.lock();
        inner.order.retain(|known| known != id);
        if let Some(handle) = inner.handles.remove(id) {
            self.release(&handle);
        }
    }

    /// Counters of the map.
    #[must_use]
    pub fn stats(&self) -> IndexStats {
        let inner = self.lock();
        IndexStats {
            created: self.created.load(Ordering::Relaxed),
            live: inner.handles.len(),
            live_watchers: self.live_watchers.load(Ordering::Relaxed),
        }
    }

    /// Stops the watcher of an index that leaves the map, and counts it down when one was running.
    fn release(&self, handle: &IndexHandle) {
        if handle.stop_watch() {
            self.live_watchers.fetch_sub(1, Ordering::Relaxed);
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
