//! Full-text search over what agents and users said: one tantivy document per turn plus one per session title,
//! updated incrementally and searched with filters, one hit per session and snippets with highlighted ranges.
//!
//! Indexing goes through an [`IndexBatch`] (one writer, committed as a unit); searching needs only `&HistoryIndex`
//! and may run on any number of threads while a batch is open. Everything blocks and belongs on a worker thread
//! or in `spawn_blocking`.

mod chunks;
mod query;
mod schema;
mod search;
mod shingle;
mod snippet;
mod warm;
mod writer;

use std::ops::Range;
use std::path::{Path, PathBuf};

use dirigent_types::AgentId;
use tantivy::{Index, IndexReader, ReloadPolicy};

pub use chunks::{MAX_CHUNK_BYTES, TurnChunk, turn_chunks};
pub use schema::SCHEMA_VERSION;
pub use writer::IndexBatch;

use crate::error::HistoryError;
use crate::meta::SessionKey;
use schema::{Fields, Marker};

/// Restricts a search or a catalog listing. Empty or absent members do not restrict.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchFilter {
    /// Only sessions of these agents.
    pub agents: Vec<AgentId>,
    /// Only sessions of this project or below it: a directory such as `/home/dev/demo`.
    pub project: Option<String>,
    /// Only sessions that used at least one of these models.
    pub models: Vec<String>,
    /// Only sessions last active at or after this time (milliseconds since the Unix epoch).
    pub updated_from_ms: Option<i64>,
    /// Only sessions last active at or before this time (milliseconds since the Unix epoch).
    pub updated_to_ms: Option<i64>,
}

/// A full-text search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchQuery {
    /// What the user typed: words (all must match), `"phrases"`, `-excluded`, `OR`, `title:word` and `prefix*`
    /// (at least three characters before the star). Malformed input never fails; at worst it matches nothing.
    pub text: String,
    /// Restrictions on the sessions to search.
    pub filter: SearchFilter,
    /// How many sessions to return at most (1 to 100).
    pub limit: usize,
}

impl SearchQuery {
    /// A query for `text` over every session, asking for [`DEFAULT_LIMIT`] sessions.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), filter: SearchFilter::default(), limit: DEFAULT_LIMIT }
    }
}

/// Sessions a search returns when the caller has no preference.
pub const DEFAULT_LIMIT: usize = 50;
/// The most sessions one search returns.
pub const MAX_LIMIT: usize = 100;

/// A piece of a document's text with the words that matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    /// Plain text, never markup: show it escaped.
    pub text: String,
    /// Byte ranges into `text`, on character boundaries, in order and without overlap, one per matching word.
    pub highlights: Vec<Range<usize>>,
}

/// The best match of one session.
#[derive(Debug, Clone, PartialEq)]
pub struct IndexHit {
    /// The session.
    pub key: SessionKey,
    /// The transcript item to jump to (the prompt that opened the matching turn); `None` when only the title
    /// matched.
    pub item_index: Option<u32>,
    /// The matching text with highlights.
    pub snippet: Option<Snippet>,
    /// Relevance of the session's best document; hits come back in descending order of it.
    pub score: f32,
}

/// The full-text index of all sessions: a tantivy index plus the reader that searches it.
pub struct HistoryIndex {
    index: Index,
    reader: IndexReader,
    fields: Fields,
    id: String,
    location: PathBuf,
}

impl std::fmt::Debug for HistoryIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistoryIndex")
            .field("location", &self.location)
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl HistoryIndex {
    /// Opens the index in `dir`, creating it when the directory is empty. A directory written with another
    /// [`SCHEMA_VERSION`], or one that cannot be opened, is cleared and created again (the index is derived data);
    /// [`Self::id`] then differs, which tells a catalog to index every session again.
    pub fn open(dir: &Path) -> Result<Self, HistoryError> {
        Self::open_with_schema_version(dir, SCHEMA_VERSION)
    }

    /// Like [`Self::open`] for an index of the given layout version: what [`Self::open`] does with the version
    /// this build writes, and what a build with another version does to this build's index.
    pub fn open_with_schema_version(dir: &Path, schema_version: u32) -> Result<Self, HistoryError> {
        std::fs::create_dir_all(dir).map_err(|err| HistoryError::io(dir, err))?;
        let (schema, fields) = schema::build();
        if let Some(marker) = Marker::read(dir).filter(|marker| marker.schema_version == schema_version)
            && let Ok(index) = Index::open_in_dir(dir)
        {
            return Self::assemble(index, fields, marker.id, dir);
        }
        clear_directory(dir)?;
        let index = Index::create_in_dir(dir, schema).map_err(|err| index_error(dir, err))?;
        let marker = Marker::fresh(schema_version);
        marker.write(dir)?;
        Self::assemble(index, fields, marker.id, dir)
    }

    /// An index that lives in memory and disappears with the value. For tests and tools.
    pub fn in_memory() -> Result<Self, HistoryError> {
        let (schema, fields) = schema::build();
        let location = PathBuf::from("<memory>");
        Self::assemble(Index::create_in_ram(schema), fields, Marker::fresh(SCHEMA_VERSION).id, &location)
    }

    fn assemble(index: Index, fields: Fields, id: String, location: &Path) -> Result<Self, HistoryError> {
        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .try_into()
            .map_err(|err| index_error(location, err))?;
        let this = Self { index, reader, fields, id, location: location.to_path_buf() };
        this.warm();
        Ok(this)
    }

    /// Touches everything a search reads in every segment once: the files go through the page cache, then the
    /// term dictionaries and fast-field columns of the searched fields are opened (their lazily built parts are
    /// created now instead of by the first query). Called when the index is opened.
    fn warm(&self) {
        if self.location.as_os_str() != "<memory>" {
            warm::touch_files(&self.location);
        }
        let searcher = self.reader.searcher();
        for segment in searcher.segment_readers() {
            for field in [self.fields.title, self.fields.text, self.fields.pairs] {
                if let Ok(inverted) = segment.inverted_index(field) {
                    let _ = inverted.terms().num_terms();
                }
            }
            let fast = segment.fast_fields();
            let _ = (fast.u64("session"), fast.u64("item"));
        }
    }

    /// Identifies this incarnation of the index. It stays the same while the index is reopened and changes when
    /// the index is created again; [`crate::HistoryCatalog::bind_index`] uses it to know which sessions are in it.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Starts a batch of changes. Only one batch can exist at a time; a second one fails until the first is
    /// committed or dropped (a dropped batch discards its changes).
    pub fn batch(&self) -> Result<IndexBatch<'_>, HistoryError> {
        IndexBatch::new(self)
    }

    /// Searches the sessions committed so far. Returns at most `query.limit` hits (never more than
    /// [`MAX_LIMIT`]), one per session, best first. An empty or unusable query returns no hits.
    pub fn search(&self, query: &SearchQuery) -> Result<Vec<IndexHit>, HistoryError> {
        search::run(self, query)
    }

    fn error(&self, err: impl std::fmt::Display) -> HistoryError {
        index_error(&self.location, err)
    }
}

/// A failure of the index, reported through [`HistoryError::Unsupported`] (the error type has no variant of its
/// own for derived data).
pub(crate) fn index_error(location: &Path, err: impl std::fmt::Display) -> HistoryError {
    HistoryError::Unsupported { path: location.to_path_buf(), message: format!("full-text index: {err}") }
}

/// Removes the files in `dir` (an index directory is flat; subdirectories are left alone).
fn clear_directory(dir: &Path) -> Result<(), HistoryError> {
    let entries = std::fs::read_dir(dir).map_err(|err| HistoryError::io(dir, err))?;
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_file()) {
            std::fs::remove_file(entry.path()).map_err(|err| HistoryError::io(entry.path(), err))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_and_batch_can_be_shared_between_threads() {
        fn assert_send_sync<T: Send + Sync>() {}
        fn assert_send<T: Send>() {}
        assert_send_sync::<HistoryIndex>();
        assert_send::<IndexBatch<'static>>();
    }

    #[test]
    fn an_empty_index_finds_nothing_and_a_second_batch_waits_for_the_first() {
        let index = HistoryIndex::in_memory().unwrap();
        let found = index.search(&SearchQuery::new("anything")).unwrap();
        assert!(found.is_empty(), "{found:?}");
        let first = index.batch().unwrap();
        assert!(index.batch().is_err(), "one writer at a time");
        drop(first);
        index.batch().unwrap().commit().unwrap();
    }
}
