//! Change watcher of the path index. Any change outside `.git/` marks the index stale; a stale index is rebuilt at
//! most once per [`REBUILD_WINDOW`]. Events are debounced by notify-debouncer-full before they reach this module.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::Duration;

use notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{DebounceEventResult, Debouncer, RecommendedCache, new_debouncer};

use crate::error::IndexError;
use crate::index::{Shared, rebuild_shared};

/// Quiet period after which a burst of file events becomes one batch.
pub(crate) const DEBOUNCE: Duration = Duration::from_millis(500);

/// Minimum time between two rebuilds triggered by file events.
pub(crate) const REBUILD_WINDOW: Duration = Duration::from_secs(2);

/// The notify watch of one root. Dropping it stops the watch.
pub(crate) type WatchHandle = Debouncer<RecommendedWatcher, RecommendedCache>;

/// Starts watching the root of `shared`. Events call back on notify's thread, which enters the tokio runtime that
/// was current when the watch started.
pub(crate) fn start(shared: &Arc<Shared>) -> Result<WatchHandle, IndexError> {
    let runtime = tokio::runtime::Handle::current();
    let weak: Weak<Shared> = Arc::downgrade(shared);
    let root = shared.root.path().to_path_buf();
    let handler_root = root.clone();
    let mut debouncer = new_debouncer(DEBOUNCE, None, move |result: DebounceEventResult| {
        let Some(shared) = weak.upgrade() else {
            return;
        };
        let Ok(events) = result else {
            // notify reports errors (for example an overflowed queue): treat them as a change.
            on_change(&shared, &runtime);
            return;
        };
        if events.iter().any(|event| event.event.paths.iter().any(|p| is_relevant(&handler_root, p))) {
            on_change(&shared, &runtime);
        }
    })?;
    debouncer.watch(&root, RecursiveMode::Recursive)?;
    Ok(debouncer)
}

/// `true` when `path` is under the root and not inside `.git/`.
fn is_relevant(root: &Path, path: &Path) -> bool {
    match path.strip_prefix(root) {
        Ok(rel) => rel.components().next().is_none_or(|first| first.as_os_str() != ".git"),
        Err(_) => false,
    }
}

/// Marks the index stale and rebuilds it now, or schedules one rebuild at the end of the current window.
fn on_change(shared: &Arc<Shared>, runtime: &tokio::runtime::Handle) {
    shared.stale.store(true, Ordering::Release);
    let last = shared.last_start.lock().ok().and_then(|guard| *guard);
    let wait = match last {
        Some(at) => REBUILD_WINDOW.saturating_sub(at.elapsed()),
        None => Duration::ZERO,
    };
    if wait.is_zero() {
        rebuild_if_stale(shared, runtime);
        return;
    }
    if shared.pending.swap(true, Ordering::AcqRel) {
        return;
    }
    let shared = Arc::clone(shared);
    let runtime = runtime.clone();
    std::thread::spawn(move || {
        std::thread::sleep(wait);
        shared.pending.store(false, Ordering::Release);
        rebuild_if_stale(&shared, &runtime);
    });
}

/// Starts a rebuild when the index is stale and no build is running. Enters `runtime` for `spawn_blocking`.
fn rebuild_if_stale(shared: &Arc<Shared>, runtime: &tokio::runtime::Handle) {
    if !shared.stale.load(Ordering::Acquire) {
        return;
    }
    let _guard = runtime.enter();
    rebuild_shared(shared);
}
