// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! `OpenCode`: one SQLite database holding every session in `session`, `message` and `part` rows. The database is
//! `$OPENCODE_DB` (a relative name joins the data dir, an absolute name stands alone, `:memory:` means none), else
//! `opencode.db` in `$XDG_DATA_HOME/opencode` or `~/.local/share/opencode`. Ported from Codeg's `OpenCode` parser
//! (`src-tauri/src/parsers/opencode.rs`: path resolution 1079-1160, summary rows 101-190, parts 541-860, tool
//! normalisation 1698-1934, usage 2299-2349), reduced to what Dirigent's transcript model shows.
//!
//! `OpenCode` 2's `session_v2`, `session_message` and `session_part` tables are read too (`v2.rs`); a session in
//! both stores is read from the one updated last. Not ported: the older JSON storage under the data dir (the
//! fixtures do not need it) and Codeg's sub-agent cards that fold a child session's calls into the parent.
//! `todowrite` calls become a plan, and reasoning tokens count as output.

mod fold;
mod read;
mod tools;
mod v2;

use std::path::{Path, PathBuf};

use dirigent_types::AgentId;

use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::meta::SourceLocation;
use crate::source::{HistorySource, LoadedSession, ScanEntry};
use crate::sqlite::wal_path;

/// The agent id of `OpenCode`.
pub const AGENT_ID: &str = "opencode";

/// The database file in the data directory when `$OPENCODE_DB` is not set.
const DEFAULT_DB_FILE: &str = "opencode.db";

/// Reads `OpenCode`'s session database. Every session is a row of one file, so locations carry the session id.
#[derive(Debug, Clone)]
pub struct OpencodeSource {
    agent_id: AgentId,
    db_path: Option<PathBuf>,
}

impl OpencodeSource {
    /// Reads the database that `OpenCode` launched with `env` keeps its sessions in; none for `:memory:`.
    #[must_use]
    pub fn new(env: &SourceEnv) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), db_path: database_path(env) }
    }

    /// Reads the given database file.
    #[must_use]
    pub fn with_db_path(db_path: impl Into<PathBuf>) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), db_path: Some(db_path.into()) }
    }

    /// The database file, when the source has one.
    #[must_use]
    pub fn db_path(&self) -> Option<&Path> {
        self.db_path.as_deref()
    }

    /// The database and session id of a location, when it is one of this source's sessions.
    fn session_of<'a>(&'a self, location: &'a SourceLocation) -> Result<(&'a Path, &'a str), HistoryError> {
        match (self.db_path(), location.entry.as_deref()) {
            (Some(db), Some(id)) if db == location.path.as_path() => Ok((db, id)),
            _ => Err(HistoryError::NotFound(location.path.display().to_string())),
        }
    }
}

/// The database path, as `resolve_opencode_db_path_for_env` computes it.
fn database_path(env: &SourceEnv) -> Option<PathBuf> {
    let data_dir = data_dir(env);
    match env.var("OPENCODE_DB").filter(|name| !name.is_empty()) {
        Some(name) if name.to_str() == Some(":memory:") => None,
        Some(name) => Some(data_dir.join(env.expand_tilde(name))),
        None => Some(data_dir.join(DEFAULT_DB_FILE)),
    }
}

/// `$XDG_DATA_HOME/opencode`, else `~/.local/share/opencode`; without a home, a path relative to the working dir.
fn data_dir(env: &SourceEnv) -> PathBuf {
    let base = match env.var("XDG_DATA_HOME").filter(|value| !value.is_empty()) {
        Some(value) => env.expand_tilde(value),
        None => env.home().map_or_else(PathBuf::new, |home| home.join(".local").join("share")),
    };
    base.join("opencode")
}

impl HistorySource for OpencodeSource {
    fn agent_id(&self) -> &AgentId {
        &self.agent_id
    }

    fn watch_roots(&self) -> Vec<PathBuf> {
        self.db_path.iter().flat_map(|db| [db.clone(), wal_path(db)]).collect()
    }

    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError> {
        match self.db_path() {
            Some(db) if db.is_file() => read::scan(db),
            _ => Ok(Vec::new()),
        }
    }

    fn load(&self, location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        let (db, id) = self.session_of(location)?;
        read::load(&self.agent_id, db, id)
    }
}
