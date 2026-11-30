//! File-change notifications for the watch roots of every source, debounced.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Sender;

use dirigent_types::AgentId;
use notify::event::{AccessKind, AccessMode, EventKind, ModifyKind};
use notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{DebounceEventResult, Debouncer, RecommendedCache, new_debouncer};

use super::{Core, Job};

/// Watches the roots that exist; the agents with a root that cannot be watched are reported as polled.
pub(super) struct Watcher {
    debouncer: Option<Debouncer<RecommendedWatcher, RecommendedCache>>,
    roots: Vec<(AgentId, PathBuf)>,
    watched: HashSet<PathBuf>,
}

impl Watcher {
    /// Starts watching. A watcher that cannot be created leaves every agent polled.
    pub(super) fn start(core: &Arc<Core>, tx: &Sender<Job>) -> Self {
        let roots = core
            .registry
            .agent_ids()
            .into_iter()
            .filter_map(|agent| core.registry.get(&agent).map(|source| (agent, source.watch_roots())))
            .flat_map(|(agent, roots)| roots.into_iter().map(move |root| (agent.clone(), root)))
            .collect();
        let (handler_core, handler_tx) = (Arc::clone(core), tx.clone());
        let handler = move |result: DebounceEventResult| match result {
            Ok(events) => {
                let paths: Vec<PathBuf> = events
                    .into_iter()
                    .filter(|event| is_change(&event.event.kind))
                    .flat_map(|event| event.event.paths)
                    .collect();
                if !paths.is_empty() {
                    handler_core.submit(&handler_tx, Job::Paths(paths));
                }
            }
            Err(errors) => {
                tracing::warn!(?errors, "file watcher reported errors; rescanning every store");
                handler_core.submit(&handler_tx, Job::Refresh(None));
            }
        };
        let debouncer = match new_debouncer(core.config.debounce, None, handler) {
            Ok(debouncer) => Some(debouncer),
            Err(err) => {
                tracing::warn!(%err, "cannot create a file watcher; every store is polled");
                None
            }
        };
        let mut watcher = Self { debouncer, roots, watched: HashSet::new() };
        watcher.retry();
        watcher
    }

    /// Tries to watch the roots that are not watched yet. `true` when one more root is watched now.
    pub(super) fn retry(&mut self) -> bool {
        let Some(debouncer) = self.debouncer.as_mut() else { return false };
        let mut gained = false;
        for (_, root) in &self.roots {
            if self.watched.contains(root) || !root.exists() {
                continue;
            }
            match debouncer.watch(root, RecursiveMode::Recursive) {
                Ok(()) => {
                    self.watched.insert(root.clone());
                    gained = true;
                }
                Err(err) => tracing::warn!(%err, root = %root.display(), "cannot watch; polling it"),
            }
        }
        gained
    }

    /// The agents with at least one root that is not watched.
    pub(super) fn polled_agents(&self) -> Vec<AgentId> {
        let mut polled: Vec<AgentId> = Vec::new();
        for (agent, root) in &self.roots {
            if !self.watched.contains(root) && !polled.contains(agent) {
                polled.push(agent.clone());
            }
        }
        polled
    }
}

/// Only content, name and existence changes schedule work. Reads (`Access`) and metadata-only changes (atime,
/// permissions) are ignored: otherwise the service's own reads of a store would schedule rescans of what it just read.
/// A file closed after writing is a content change.
fn is_change(kind: &EventKind) -> bool {
    match kind {
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => true,
        EventKind::Access(_) | EventKind::Modify(ModifyKind::Metadata(_)) => false,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use notify::event::{
        AccessKind, AccessMode, CreateKind, DataChange, EventKind, MetadataKind, ModifyKind, RemoveKind,
    };

    use super::is_change;

    #[test]
    fn reads_and_metadata_changes_are_not_changes() {
        assert!(!is_change(&EventKind::Access(AccessKind::Open(AccessMode::Any))));
        assert!(!is_change(&EventKind::Access(AccessKind::Close(AccessMode::Read))));
        assert!(!is_change(&EventKind::Access(AccessKind::Read)));
        assert!(!is_change(&EventKind::Modify(ModifyKind::Metadata(MetadataKind::AccessTime))));
    }

    #[test]
    fn content_name_and_existence_changes_are_changes() {
        assert!(is_change(&EventKind::Access(AccessKind::Close(AccessMode::Write))));
        assert!(is_change(&EventKind::Create(CreateKind::File)));
        assert!(is_change(&EventKind::Modify(ModifyKind::Data(DataChange::Content))));
        assert!(is_change(&EventKind::Modify(ModifyKind::Name(notify::event::RenameMode::Both))));
        assert!(is_change(&EventKind::Remove(RemoveKind::File)));
        assert!(is_change(&EventKind::Any));
    }
}
