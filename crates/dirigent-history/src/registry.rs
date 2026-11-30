//! The set of history sources, and the incremental scan that finds what changed since the caller last looked.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use dirigent_types::AgentId;

use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::meta::{SessionMeta, SourceLocation, SourceStamp};
use crate::scan::file_stamp;
use crate::source::{HistorySource, LoadedSession, ScanEntry};

/// What the caller already knows about one source: the stamp of every location it has seen, including the ones
/// that turned out empty or unreadable (so they are not read again until they change).
pub type KnownStamps = HashMap<SourceLocation, SourceStamp>;

/// The difference between a source's current state and [`KnownStamps`].
#[derive(Debug, Default)]
pub struct ScanDiff {
    /// New or changed sessions, freshly summarised.
    pub changed: Vec<SessionMeta>,
    /// Known locations that no longer exist.
    pub removed: Vec<SourceLocation>,
    /// New or changed locations that hold no conversation; remember their stamps.
    pub empty: Vec<ScanEntry>,
    /// New or changed locations that could not be read, with the reason; remember their stamps, retry on change.
    pub failed: Vec<(ScanEntry, String)>,
    /// Locations whose stamp matched.
    pub unchanged: usize,
}

impl ScanDiff {
    /// Every location this diff gives a new stamp for: changed, empty and failed ones.
    pub fn new_stamps(&self) -> impl Iterator<Item = (&SourceLocation, SourceStamp)> {
        let changed = self.changed.iter().map(|meta| (&meta.location, meta.stamp));
        let empty = self.empty.iter().map(|entry| (&entry.location, entry.stamp));
        let failed = self.failed.iter().map(|(entry, _)| (&entry.location, entry.stamp));
        changed.chain(empty).chain(failed)
    }
}

/// Holds one [`HistorySource`] per agent. Cheap to share behind an `Arc`; every method blocks.
#[derive(Default, Clone)]
pub struct SourceRegistry {
    sources: Vec<Arc<dyn HistorySource>>,
}

impl SourceRegistry {
    /// An empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A registry with every built-in source, resolved against `env`.
    #[must_use]
    pub fn with_builtin_sources(env: &SourceEnv) -> Self {
        Self { sources: crate::sources::builtin(env) }
    }

    /// Adds a source. Fails when one for the same agent is registered.
    pub fn register(&mut self, source: Arc<dyn HistorySource>) -> Result<(), HistoryError> {
        if self.get(source.agent_id()).is_some() {
            return Err(HistoryError::DuplicateSource(source.agent_id().clone()));
        }
        self.sources.push(source);
        Ok(())
    }

    /// The agents with a registered source, in registration order.
    #[must_use]
    pub fn agent_ids(&self) -> Vec<AgentId> {
        self.sources.iter().map(|source| source.agent_id().clone()).collect()
    }

    /// The source for `agent_id`.
    #[must_use]
    pub fn get(&self, agent_id: &AgentId) -> Option<Arc<dyn HistorySource>> {
        self.sources.iter().find(|source| source.agent_id() == agent_id).cloned()
    }

    fn require(&self, agent_id: &AgentId) -> Result<Arc<dyn HistorySource>, HistoryError> {
        self.get(agent_id).ok_or_else(|| HistoryError::UnknownSource(agent_id.clone()))
    }

    /// Scans one source and summarises every location whose stamp differs from `known`. Per-location failures
    /// land in [`ScanDiff::failed`]; only a failing scan of the whole store is an error.
    pub fn refresh(&self, agent_id: &AgentId, known: &KnownStamps) -> Result<ScanDiff, HistoryError> {
        let source = self.require(agent_id)?;
        let entries = source.scan()?;
        let mut diff = ScanDiff::default();
        let mut seen = HashSet::with_capacity(entries.len());
        for entry in entries {
            seen.insert(entry.location.clone());
            consider(source.as_ref(), entry, known, &mut diff);
        }
        let mut removed: Vec<SourceLocation> =
            known.keys().filter(|location| !seen.contains(*location)).cloned().collect();
        removed.sort();
        diff.removed = removed;
        Ok(diff)
    }

    /// Refreshes only the sessions behind `changed` paths (file-change notifications). Falls back to a full
    /// [`Self::refresh`] when the source cannot map a path to a single-file session.
    pub fn refresh_paths(
        &self,
        agent_id: &AgentId,
        changed: &[PathBuf],
        known: &KnownStamps,
    ) -> Result<ScanDiff, HistoryError> {
        let source = self.require(agent_id)?;
        let mut locations = Vec::with_capacity(changed.len());
        for path in changed {
            match source.locate(path) {
                Some(location) if location.entry.is_none() => locations.push(location),
                _ => return self.refresh(agent_id, known),
            }
        }
        locations.sort();
        locations.dedup();
        let mut diff = ScanDiff::default();
        for location in locations {
            match file_stamp(&location.path) {
                Ok(stamp) => consider(source.as_ref(), ScanEntry { location, stamp }, known, &mut diff),
                Err(HistoryError::NotFound(_)) if known.contains_key(&location) => {
                    diff.removed.push(location);
                }
                Err(HistoryError::NotFound(_)) => {}
                Err(err) => {
                    let entry = ScanEntry { location, stamp: SourceStamp::default() };
                    diff.failed.push((entry, err.to_string()));
                }
            }
        }
        Ok(diff)
    }

    /// Refreshes every source on up to `threads` worker threads (at least one). Results come back in
    /// registration order; a source missing from `known` is scanned from scratch.
    #[must_use]
    pub fn refresh_all(
        &self,
        known: &HashMap<AgentId, KnownStamps>,
        threads: usize,
    ) -> Vec<(AgentId, Result<ScanDiff, HistoryError>)> {
        let empty = KnownStamps::new();
        let next = AtomicUsize::new(0);
        let workers = threads.clamp(1, self.sources.len().max(1));
        let mut done: HashMap<usize, Result<ScanDiff, HistoryError>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    scope.spawn(|| {
                        let mut mine = Vec::new();
                        loop {
                            let index = next.fetch_add(1, Ordering::Relaxed);
                            let Some(source) = self.sources.get(index) else { break };
                            let agent_id = source.agent_id();
                            mine.push((index, self.refresh(agent_id, known.get(agent_id).unwrap_or(&empty))));
                        }
                        mine
                    })
                })
                .collect();
            handles.into_iter().filter_map(|handle| handle.join().ok()).flatten().collect()
        });
        self.sources
            .iter()
            .enumerate()
            .map(|(index, source)| {
                let agent_id = source.agent_id().clone();
                let result =
                    done.remove(&index).unwrap_or_else(|| Err(HistoryError::UnknownSource(agent_id.clone())));
                (agent_id, result)
            })
            .collect()
    }

    /// Loads one session in full.
    pub fn load(&self, agent_id: &AgentId, location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        self.require(agent_id)?.load(location)
    }

    /// The agents whose watch roots contain `path`, so a change notification reaches the right source.
    #[must_use]
    pub fn agents_watching(&self, path: &Path) -> Vec<AgentId> {
        self.sources
            .iter()
            .filter(|source| source.watch_roots().iter().any(|root| path.starts_with(root)))
            .map(|source| source.agent_id().clone())
            .collect()
    }
}

fn consider(source: &dyn HistorySource, entry: ScanEntry, known: &KnownStamps, diff: &mut ScanDiff) {
    if known.get(&entry.location) == Some(&entry.stamp) {
        diff.unchanged += 1;
        return;
    }
    match source.read_meta(&entry) {
        Ok(Some(meta)) => diff.changed.push(meta),
        Ok(None) => diff.empty.push(entry),
        Err(err) => diff.failed.push((entry, err.to_string())),
    }
}
