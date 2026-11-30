//! Bringing the full-text index up to date with the catalog: drop what left, read and add what changed.

use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::sync_channel;
use std::time::Instant;

use dirigent_types::Transcript;

use super::notifier::Notifier;
use super::worker::report;
use super::{Core, ServicePhase, dirigent, sql};
use crate::catalog::CatalogEntry;
use crate::error::HistoryError;
use crate::index::IndexBatch;
use crate::meta::{SessionKey, SourceStamp};
use crate::source::LoadedSession;

/// Removes the documents of sessions that left the catalog, then indexes every session the index lacks.
/// Problems are reported and left for the next round; they never stop the worker.
pub(super) fn flush(core: &Core, notifier: &mut Notifier) {
    if let Err(err) = remove_gone(core, notifier).and_then(|()| index_pending(core, notifier)) {
        report(core, "updating the full-text index", &err);
    }
}

/// A commit made the new state searchable: the revision grows and subscribers hear about it.
pub(super) fn committed(core: &Core, notifier: &mut Notifier) {
    if let Err(err) = sql::bump_revision(&core.catalog_file) {
        report(core, "bumping the revision", &err);
    }
    notifier.after_change(core);
}

fn remove_gone(core: &Core, notifier: &mut Notifier) -> Result<(), HistoryError> {
    while !core.is_stopping() {
        let keys = core.catalog.pending_removals(1_000)?;
        if keys.is_empty() {
            break;
        }
        core.shared.set_phase(ServicePhase::Indexing);
        let mut batch = core.index.batch()?;
        for key in &keys {
            batch.remove_session(key)?;
        }
        batch.commit()?;
        core.catalog.mark_removed(&keys)?;
        committed(core, notifier);
    }
    Ok(())
}

fn index_pending(core: &Core, notifier: &mut Notifier) -> Result<(), HistoryError> {
    let per_chunk = core.config.commit_every.max(1);
    // A session that cannot be indexed now (unreadable, or changed again while it was read) is tried once per
    // round; the next change notification brings it back.
    let mut attempted: HashSet<String> = HashSet::new();
    while !core.is_stopping() {
        let pending = core.catalog.pending_index(attempted.len() + per_chunk)?;
        let chunk: Vec<CatalogEntry> = pending
            .into_iter()
            .filter(|entry| !attempted.contains(&entry.meta.key.to_string()))
            .take(per_chunk)
            .collect();
        if chunk.is_empty() {
            break;
        }
        core.shared.set_phase(ServicePhase::Indexing);
        attempted.extend(chunk.iter().map(|entry| entry.meta.key.to_string()));
        index_chunk(core, &chunk, notifier)?;
    }
    Ok(())
}

/// The batch being filled, and what is waiting for its commit.
struct Run<'a> {
    core: &'a Core,
    batch: Option<IndexBatch<'a>>,
    marks: Vec<(SessionKey, SourceStamp)>,
    since: Instant,
}

impl Run<'_> {
    fn add(&mut self, entry: &CatalogEntry, loaded: LoadedSession) -> Result<(), HistoryError> {
        let entry = CatalogEntry { meta: loaded.meta, ..entry.clone() };
        if let Some(batch) = self.batch.as_mut() {
            batch.put_session(&entry, &loaded.transcript)?;
        }
        self.marks.push((entry.meta.key, entry.meta.stamp));
        Ok(())
    }

    fn is_due(&self) -> bool {
        self.marks.len() >= self.core.config.commit_every
            || (!self.marks.is_empty() && self.since.elapsed() >= self.core.config.commit_interval)
    }

    /// Commits what the batch holds and opens the next one.
    fn commit(&mut self, notifier: &mut Notifier) -> Result<(), HistoryError> {
        if let Some(batch) = self.batch.take() {
            batch.commit()?;
        }
        self.core.catalog.mark_indexed_batch(&self.marks)?;
        self.marks.clear();
        self.since = Instant::now();
        committed(self.core, notifier);
        if !self.core.is_stopping() {
            self.batch = Some(self.core.index.batch()?);
        }
        Ok(())
    }
}

/// Reads `entries` on up to `load_threads` threads and puts them into the index, committing every
/// `commit_every` sessions or `commit_interval`, so that results appear while a large history is still read.
fn index_chunk(core: &Core, entries: &[CatalogEntry], notifier: &mut Notifier) -> Result<(), HistoryError> {
    let threads = core.config.load_threads.clamp(1, entries.len().max(1));
    let next = AtomicUsize::new(0);
    let (tx, rx) = sync_channel::<(usize, Result<LoadedSession, HistoryError>)>(threads * 2);
    let mut run = Run { core, batch: Some(core.index.batch()?), marks: Vec::new(), since: Instant::now() };
    let mut outcome = Ok(());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            let (tx, next) = (tx.clone(), &next);
            scope.spawn(move || {
                while !core.is_stopping() {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(entry) = entries.get(index) else { break };
                    if tx.send((index, load(core, entry))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        // Leaving the loop early drops the receiver, which ends the loader threads.
        for (index, loaded) in rx {
            let step = match loaded {
                Ok(loaded) => run.add(&entries[index], loaded),
                Err(err) => {
                    report(core, &format!("reading {}", entries[index].meta.key), &err);
                    Ok(())
                }
            };
            match step.and_then(|()| if run.is_due() { run.commit(notifier) } else { Ok(()) }) {
                Ok(()) => {}
                Err(err) => {
                    outcome = Err(err);
                    break;
                }
            }
        }
    });
    outcome?;
    if !run.marks.is_empty() {
        run.commit(notifier)?;
    }
    Ok(())
}

fn load(core: &Core, entry: &CatalogEntry) -> Result<LoadedSession, HistoryError> {
    if dirigent::is_dirigent_location(&entry.meta.location) {
        // A session only Dirigent knows has no store to read; its transcript was given once, when it was fed.
        return Ok(LoadedSession {
            meta: entry.meta.clone(),
            transcript: Transcript::new(),
            skipped_lines: 0,
        });
    }
    core.registry.load(&entry.meta.key.agent_id, &entry.meta.location)
}
