//! File-change notifications for the watch roots of every source, debounced.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Sender;

use dirigent_types::AgentId;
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
                let paths: Vec<PathBuf> = events.into_iter().flat_map(|event| event.event.paths).collect();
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
