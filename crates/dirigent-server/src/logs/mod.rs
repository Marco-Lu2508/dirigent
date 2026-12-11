//! The server's log ring: a bounded, sequenced buffer of redacted log entries (P2 decision D11).
//!
//! Entries arrive from the `tracing` layer in [`layer`], which redacts each event before it calls [`LogRing::push_with`].
//! The ring therefore never holds unredacted text.

mod file;
mod format;
mod layer;
pub mod routes;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use dirigent_types::LogEntry;

pub use file::{DEFAULT_ROTATE_BYTES, FileSink, ROTATED_FILES};
pub use format::{event_to_entry, scrub_token_query};
pub use layer::{HubSlot, LogLayer, SecretsSlot};

/// The stores a server state keeps its logs in: the ring the log routes read, the optional file sink that receives the
/// same redacted entries, and the hub slot that the state fills when its hub is created.
#[derive(Debug, Clone)]
pub struct LogHandles {
    /// The ring that the log routes read and the tracing layer writes into.
    pub ring: Arc<LogRing>,
    /// The file sink, when logs are also written to disk.
    pub file: Option<Arc<FileSink>>,
    /// The hub that warnings and errors are published on. Filled by [`crate::app::AppState`] at assembly.
    pub hub: HubSlot,
}

impl Default for LogHandles {
    /// A fresh ring with the default bounds, no file sink and an empty hub slot.
    fn default() -> Self {
        Self { ring: Arc::new(LogRing::with_defaults()), file: None, hub: Arc::new(OnceLock::new()) }
    }
}

/// Entries kept by default (D11).
pub const DEFAULT_MAX_ENTRIES: usize = 10_000;

/// Bytes kept by default: 8 MiB (D11).
pub const DEFAULT_MAX_BYTES: usize = 8 * 1024 * 1024;

/// Fixed accounting per entry on top of its text, so that entries with empty text still take up room.
const ENTRY_OVERHEAD: usize = 64;

/// Approximate memory cost of one entry: its target, message, field keys and field values, plus a fixed overhead.
#[must_use]
pub fn entry_bytes(entry: &LogEntry) -> usize {
    let fields: usize = entry.fields.iter().map(|(key, value)| key.len() + value.len()).sum();
    ENTRY_OVERHEAD + entry.target.len() + entry.message.len() + fields
}

#[derive(Debug)]
struct Inner {
    next_seq: u64,
    bytes: usize,
    entries: VecDeque<LogEntry>,
}

/// A bounded ring of log entries. Oldest entries are dropped first when either bound is exceeded. `Send + Sync`.
#[derive(Debug)]
pub struct LogRing {
    max_entries: usize,
    max_bytes: usize,
    inner: Mutex<Inner>,
}

impl LogRing {
    /// Creates an empty ring that keeps at most `max_entries` entries and `max_bytes` bytes (see [`entry_bytes`]).
    /// Sequence numbers start at 1.
    #[must_use]
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            max_entries,
            max_bytes,
            inner: Mutex::new(Inner { next_seq: 1, bytes: 0, entries: VecDeque::new() }),
        }
    }

    /// Creates an empty ring with the default bounds ([`DEFAULT_MAX_ENTRIES`], [`DEFAULT_MAX_BYTES`]).
    #[must_use]
    pub fn with_defaults() -> Self {
        Self::new(DEFAULT_MAX_ENTRIES, DEFAULT_MAX_BYTES)
    }

    /// Builds an entry with the next sequence number, stores it and returns a copy of it for publishing.
    /// `build` runs under the ring lock, so the number it receives is the number stored.
    pub fn push_with(&self, build: impl FnOnce(u64) -> LogEntry) -> LogEntry {
        let mut inner = self.lock();
        let seq = inner.next_seq;
        inner.next_seq += 1;
        let entry = build(seq);
        inner.bytes += entry_bytes(&entry);
        inner.entries.push_back(entry.clone());
        while inner.entries.len() > self.max_entries || inner.bytes > self.max_bytes {
            let Some(old) = inner.entries.pop_front() else { break };
            inner.bytes -= entry_bytes(&old);
        }
        entry
    }

    /// Up to `limit` entries with a sequence number greater than `seq`, oldest first.
    #[must_use]
    pub fn since(&self, seq: u64, limit: usize) -> Vec<LogEntry> {
        self.scan_after(seq, limit, |_| true)
    }

    /// Up to `limit` entries with a sequence number greater than `seq` that `keep` accepts, oldest first.
    #[must_use]
    pub fn scan_after(&self, seq: u64, limit: usize, keep: impl Fn(&LogEntry) -> bool) -> Vec<LogEntry> {
        let inner = self.lock();
        let start = inner.entries.partition_point(|entry| entry.seq <= seq);
        inner.entries.iter().skip(start).filter(|entry| keep(entry)).take(limit).cloned().collect()
    }

    /// Empties the ring. Sequence numbers keep counting, so an entry stored later never reuses a number.
    pub fn clear(&self) {
        let mut inner = self.lock();
        inner.entries.clear();
        inner.bytes = 0;
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A panic while the lock is held cannot leave the counters inconsistent, so a poisoned ring keeps serving.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
