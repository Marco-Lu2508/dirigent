//! The history catalog: a rebuildable SQLite file with one row per session, the stamps that make rescans cheap
//! and the bookkeeping that tells which sessions the full-text index still lacks.
//!
//! The catalog is derived data. Deleting the file, or opening one written by a newer build, loses nothing but a
//! rescan. Every method opens its own connection (WAL mode, so readers never wait for the single writer), blocks,
//! and belongs on a worker thread or in `spawn_blocking`.
//!
//! # Keeping the catalog and the index in step
//!
//! One worker does all the writing, in this order:
//!
//! 1. Start-up: [`HistoryCatalog::bind_index`] with [`crate::HistoryIndex::id`] (a new or recreated index makes
//!    every session pending), then per agent [`HistoryCatalog::check_format_version`].
//! 2. Per refresh: [`HistoryCatalog::known_stamps`], [`crate::SourceRegistry::refresh`], [`HistoryCatalog::apply`].
//! 3. Removals: [`HistoryCatalog::pending_removals`], [`crate::IndexBatch::remove_session`] for each, commit, then
//!    [`HistoryCatalog::mark_removed`].
//! 4. Indexing: [`HistoryCatalog::pending_index`], load each session, [`crate::IndexBatch::put_session`], commit,
//!    then [`HistoryCatalog::mark_indexed_batch`] with the stamps of what was loaded.
//!
//! A crash between a commit and its mark only repeats work: documents are replaced, never duplicated.

mod apply;
mod queries;
mod schema;

use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use dirigent_types::AgentId;
use rusqlite::{Connection, ErrorCode, OptionalExtension, Transaction, TransactionBehavior};

use crate::error::HistoryError;
use crate::meta::{SessionKey, SessionMeta, SourceLocation, SourceStamp};
use crate::registry::{KnownStamps, ScanDiff};

/// How long a statement waits for a lock held by another connection.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// A session as the catalog knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogEntry {
    /// What the source read from the agent's store.
    pub meta: SessionMeta,
    /// The project the session belongs to, derived from its working directory (see [`crate::project_root`]);
    /// `None` when the agent recorded no working directory.
    pub project: Option<String>,
    /// The Dirigent session that drove this session, when there is one.
    pub dirigent_session: Option<String>,
}

/// Where a page of [`HistoryCatalog::list`] ended; pass it back to get the next page. Sessions inserted or
/// removed between two pages never make a session appear twice or get skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListCursor {
    /// `updated_at_ms` of the last session of the page.
    pub updated_at_ms: i64,
    /// Its key (`agent_id:native_id`), which orders sessions with the same time.
    pub key: String,
}

impl fmt::Display for ListCursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.updated_at_ms, self.key)
    }
}

impl FromStr for ListCursor {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (time, key) = value.split_once(':').ok_or_else(|| format!("not a list cursor: {value}"))?;
        let updated_at_ms = time.parse().map_err(|_| format!("not a list cursor: {value}"))?;
        Ok(Self { updated_at_ms, key: key.to_owned() })
    }
}

/// The catalog file. Cheap to clone around by reference; `Send + Sync`.
#[derive(Debug)]
pub struct HistoryCatalog {
    path: PathBuf,
}

impl HistoryCatalog {
    /// Opens the catalog at `path`, creating the file and its directory when they do not exist and migrating an
    /// older schema. A file that is not a database, or that a newer build wrote, is replaced by an empty catalog.
    pub fn open(path: &Path) -> Result<Self, HistoryError> {
        if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|err| HistoryError::io(parent, err))?;
        }
        let catalog = Self { path: path.to_path_buf() };
        match catalog.initialise() {
            Ok(true) => return Ok(catalog),
            Ok(false) => {}
            Err(err) if is_unusable_file(&err) => {}
            Err(err) => return Err(catalog.error(err)),
        }
        catalog.remove_files()?;
        match catalog.initialise() {
            Ok(true) => Ok(catalog),
            Ok(false) => Err(catalog.error("the schema of a new catalog is newer than this build")),
            Err(err) => Err(catalog.error(err)),
        }
    }

    /// Makes the schema current. `Ok(false)` when the file belongs to a newer build.
    fn initialise(&self) -> rusqlite::Result<bool> {
        let mut conn = self.connect()?;
        let mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
        debug_assert!(mode.eq_ignore_ascii_case("wal") || mode.eq_ignore_ascii_case("memory"), "{mode}");
        Ok(matches!(schema::migrate(&mut conn)?, schema::Found::Ready))
    }

    fn remove_files(&self) -> Result<(), HistoryError> {
        for suffix in ["", "-wal", "-shm"] {
            let mut name = self.path.clone().into_os_string();
            name.push(suffix);
            match std::fs::remove_file(PathBuf::from(name)) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(HistoryError::io(&self.path, err)),
            }
        }
        Ok(())
    }

    fn connect(&self) -> rusqlite::Result<Connection> {
        let conn = Connection::open(&self.path)?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Ok(conn)
    }

    /// A failure of the catalog, reported through [`HistoryError::Unsupported`] (the error type has no variant of
    /// its own for derived data).
    fn error(&self, err: impl fmt::Display) -> HistoryError {
        HistoryError::Unsupported { path: self.path.clone(), message: format!("history catalog: {err}") }
    }

    /// Runs `body` on a fresh connection.
    fn read<T>(&self, body: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T, HistoryError> {
        let conn = self.connect().map_err(|err| self.error(err))?;
        body(&conn).map_err(|err| self.error(err))
    }

    /// Runs `body` in one write transaction; a failure rolls everything back.
    fn write<T>(
        &self,
        body: impl FnOnce(&Transaction<'_>) -> rusqlite::Result<T>,
    ) -> Result<T, HistoryError> {
        let mut conn = self.connect().map_err(|err| self.error(err))?;
        let run = |conn: &mut Connection| -> rusqlite::Result<T> {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let out = body(&tx)?;
            tx.commit()?;
            Ok(out)
        };
        run(&mut conn).map_err(|err| self.error(err))
    }

    /// The stamp of every location of `agent` the catalog has seen, including empty and unreadable ones: the
    /// `known` argument of [`crate::SourceRegistry::refresh`].
    pub fn known_stamps(&self, agent: &AgentId) -> Result<KnownStamps, HistoryError> {
        self.read(|conn| {
            let mut statement = conn.prepare_cached(
                "SELECT path, entry, len, modified_ms FROM history_stamp WHERE agent_id = ?1",
            )?;
            let rows = statement.query_map([agent.as_str()], |row| {
                let location =
                    SourceLocation { path: PathBuf::from(row.get::<_, String>(0)?), entry: row.get(1)? };
                let stamp = SourceStamp {
                    len: u64::try_from(row.get::<_, i64>(2)?).unwrap_or(0),
                    modified_ms: row.get(3)?,
                };
                Ok((location, stamp))
            })?;
            rows.collect()
        })
    }

    /// Records the format version `agent`'s source reads with. When the catalog knew another version, the
    /// agent's stamps and sessions are dropped so that the next refresh reads everything again, and `false` is
    /// returned. The first call for an agent, and a call with the recorded version, return `true`.
    pub fn check_format_version(&self, agent: &AgentId, version: u32) -> Result<bool, HistoryError> {
        self.write(|tx| {
            let recorded: Option<i64> = tx
                .query_row(
                    "SELECT format_version FROM history_source WHERE agent_id = ?1",
                    [agent.as_str()],
                    |row| row.get(0),
                )
                .optional()?;
            let current = recorded.is_none_or(|recorded| recorded == i64::from(version));
            if !current {
                apply::drop_agent(tx, agent.as_str())?;
            }
            tx.execute(
                "INSERT INTO history_source (agent_id, format_version) VALUES (?1, ?2)
                 ON CONFLICT (agent_id) DO UPDATE SET format_version = excluded.format_version",
                (agent.as_str(), i64::from(version)),
            )?;
            Ok(current)
        })
    }

    /// Applies what a refresh found for `agent` in one transaction: changed sessions are inserted or replaced
    /// (and become pending for the index), removed and now empty locations delete their session, and every
    /// location's stamp is recorded. Raises [`Self::revision`] when the diff contains anything.
    pub fn apply(&self, agent: &AgentId, diff: &ScanDiff) -> Result<(), HistoryError> {
        if diff.changed.is_empty()
            && diff.removed.is_empty()
            && diff.empty.is_empty()
            && diff.failed.is_empty()
        {
            return Ok(());
        }
        self.write(|tx| apply::apply(tx, agent, diff))
    }

    /// Tells the catalog which incarnation of the full-text index it feeds (see [`crate::HistoryIndex::id`]).
    /// When it is another one than before (first start, index deleted, schema change), every session becomes
    /// pending again and `true` is returned.
    pub fn bind_index(&self, index_id: &str) -> Result<bool, HistoryError> {
        self.write(|tx| {
            if queries::meta_get(tx, "index_id")?.as_deref() == Some(index_id) {
                return Ok(false);
            }
            tx.execute("UPDATE history_session SET indexed_len = NULL, indexed_modified_ms = NULL", [])?;
            tx.execute("DELETE FROM history_removed", [])?;
            queries::meta_set(tx, "index_id", index_id)?;
            Ok(true)
        })
    }

    /// Up to `limit` sessions the index does not hold in their current state, newest first.
    pub fn pending_index(&self, limit: usize) -> Result<Vec<CatalogEntry>, HistoryError> {
        self.read(|conn| queries::pending(conn, limit))
    }

    /// Records that the index now holds `key` as it was at `stamp`. Ignored when the catalog has seen the
    /// session change since (it stays pending).
    pub fn mark_indexed(&self, key: &SessionKey, stamp: SourceStamp) -> Result<(), HistoryError> {
        self.mark_indexed_batch(&[(key.clone(), stamp)])
    }

    /// [`Self::mark_indexed`] for many sessions in one transaction: the usual end of an index batch.
    pub fn mark_indexed_batch(&self, indexed: &[(SessionKey, SourceStamp)]) -> Result<(), HistoryError> {
        self.write(|tx| indexed.iter().try_for_each(|(key, stamp)| queries::mark_indexed(tx, key, *stamp)))
    }

    /// Up to `limit` keys of sessions that left the catalog but may still have documents in the index.
    pub fn pending_removals(&self, limit: usize) -> Result<Vec<SessionKey>, HistoryError> {
        self.read(|conn| queries::pending_removals(conn, limit))
    }

    /// Records that the index no longer holds these sessions.
    pub fn mark_removed(&self, keys: &[SessionKey]) -> Result<(), HistoryError> {
        self.write(|tx| {
            let mut statement = tx.prepare_cached("DELETE FROM history_removed WHERE key = ?1")?;
            keys.iter().try_for_each(|key| statement.execute([key.to_string()]).map(drop))
        })
    }

    /// Sessions matching `filter`, newest first, at most `limit` (1 to 500) of them after the session `after`
    /// names. The cursor is `Some` when more sessions follow.
    pub fn list(
        &self,
        filter: &crate::SearchFilter,
        after: Option<&ListCursor>,
        limit: usize,
    ) -> Result<(Vec<CatalogEntry>, Option<ListCursor>), HistoryError> {
        self.read(|conn| queries::list(conn, filter, after, limit))
    }

    /// The entries for `keys`, in the order of `keys`; unknown keys are left out.
    pub fn get_many(&self, keys: &[SessionKey]) -> Result<Vec<CatalogEntry>, HistoryError> {
        self.read(|conn| queries::get_many(conn, keys))
    }

    /// Grows whenever [`Self::apply`] changed something. A client that remembers it knows when to look again.
    pub fn revision(&self) -> Result<u64, HistoryError> {
        self.read(|conn| {
            Ok(queries::meta_get(conn, "revision")?.and_then(|text| text.parse().ok()).unwrap_or(0))
        })
    }
}

/// Whether the file at the catalog's path is no database at all (or a damaged one): it is replaced.
fn is_unusable_file(err: &rusqlite::Error) -> bool {
    matches!(err.sqlite_error_code(), Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt))
}
