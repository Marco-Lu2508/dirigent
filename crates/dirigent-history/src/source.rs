//! The interface every agent's history reader implements.

use std::path::{Path, PathBuf};

use dirigent_types::{AgentId, Transcript};

use crate::error::HistoryError;
use crate::meta::{SessionMeta, SourceLocation, SourceStamp};

/// One session location found by a cheap scan, with the stamp that tells whether it changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanEntry {
    /// Where the session lives.
    pub location: SourceLocation,
    /// Its current stamp.
    pub stamp: SourceStamp,
}

/// A fully read session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedSession {
    /// Its summary, read in the same pass as the transcript, so both describe the same bytes.
    pub meta: SessionMeta,
    /// Its items in Dirigent's model, built with [`Transcript::apply`] like a live session.
    pub transcript: Transcript,
    /// Lines or records that could not be read at all (invalid UTF-8, invalid JSON, a truncated last line).
    /// Records that were read but are of an unknown kind are ignored silently and not counted.
    pub skipped_lines: u32,
}

/// Reads one agent's own session store.
///
/// Every method blocks on file I/O: call it from `spawn_blocking` or a dedicated thread, never on the async
/// runtime. No method may panic on any input; data that cannot be understood is skipped.
pub trait HistorySource: Send + Sync {
    /// The agent whose store this source reads. Unique within a [`crate::SourceRegistry`].
    fn agent_id(&self) -> &AgentId;

    /// Version of this source's mapping. Bump it when a fix changes what the source reads out of unchanged files;
    /// catalogs that recorded an older version re-read every session of the agent.
    fn format_version(&self) -> u32 {
        1
    }

    /// Directories (or files) whose changes can change this source's sessions. The server watches them; a path
    /// that does not exist yet is still listed, so the source starts working once the agent is installed.
    fn watch_roots(&self) -> Vec<PathBuf>;

    /// Lists every session location with its stamp. Must stay cheap: a directory walk with `stat` calls, or one
    /// query against an index table. Never parses transcripts. A missing store yields an empty list.
    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError>;

    /// Maps a changed path below a watch root to the session location it belongs to, so a file-change
    /// notification refreshes one session instead of rescanning the store. `None` means "rescan the store".
    fn locate(&self, changed: &Path) -> Option<SourceLocation> {
        let _ = changed;
        None
    }

    /// Reads the summary of one session. `Ok(None)` when the location holds no conversation (an empty file, a
    /// file of another kind). The default loads the whole session; sources override it with a cheaper pass.
    fn read_meta(&self, entry: &ScanEntry) -> Result<Option<SessionMeta>, HistoryError> {
        let loaded = self.load(&entry.location)?;
        Ok((loaded.meta.message_count > 0).then_some(loaded.meta))
    }

    /// Reads the whole session: summary and transcript.
    fn load(&self, location: &SourceLocation) -> Result<LoadedSession, HistoryError>;
}
