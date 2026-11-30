// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Hermes Agent: one SQLite database, `state.db`, under `$HERMES_HOME` (verbatim, trimmed) or `~/.hermes`. Ported
//! from Codeg's `HermesParser` (`src-tauri/src/parsers/hermes.rs`): home resolution (566-632), listing (103-196),
//! transcript (197-370), summary row (633-677), content parts (742-876), tool calls (877-909). Schema facts are
//! from Hermes' `persistence/sqlite/_schema_ddl.py` (schema 33), see `docs/plans/P1-hermes-interfaces.md` section 4.
//!
//! Not ported: lineage usage and session stats (371-533), cost, sub-agent inlining (sub-agents are listed as their
//! own sessions with `parent`), and the git metadata columns, and compaction summaries (`_compressed_summary` rows), which are not shown yet. Usage is the session's own token columns, the
//! authoritative totals in Hermes' own terms.
//!
//! Choices: the database is one shared file, so `locate` is `None` and every change rescans. A session is listed
//! when it has at least one active, non-system message and is not archived. The summary and the transcript come
//! from one fold, so `read_meta` and `load` agree (C7); `read_meta` is the default, which loads the session.

mod content;
mod db;
mod fold;
mod tools;

use std::path::{Path, PathBuf};

use dirigent_types::{AgentId, Transcript};

use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::meta::{SessionKey, SessionMeta, SourceLocation, SourceStamp, TokenUsage, push_unique_model};
use crate::source::{HistorySource, LoadedSession, ScanEntry};
use crate::sqlite;

/// The agent id of Hermes Agent.
pub const AGENT_ID: &str = "hermes";

/// The database file inside the Hermes home.
const DATABASE_FILE: &str = "state.db";

/// Largest epoch time read as seconds (Codeg `EPOCH_MAX`); larger or negative values are damage and not activity.
const EPOCH_MAX_SECS: f64 = 4_200_000_000.0;

/// Reads Hermes Agent's `state.db`.
#[derive(Debug, Clone)]
pub struct HermesSource {
    agent_id: AgentId,
    database: Option<PathBuf>,
}

impl HermesSource {
    /// Reads `$HERMES_HOME/state.db`, else `~/.hermes/state.db`.
    #[must_use]
    pub fn new(env: &SourceEnv) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), database: home(env).map(|home| home.join(DATABASE_FILE)) }
    }

    /// Reads the database in the given Hermes home directory (the one that holds `state.db`).
    #[must_use]
    pub fn with_home(home: impl Into<PathBuf>) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), database: Some(home.into().join(DATABASE_FILE)) }
    }

    fn database(&self) -> Option<&Path> {
        self.database.as_deref()
    }

    /// Reads one session: its summary and its transcript from one fold.
    fn read(location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        let path = location.path.as_path();
        let id =
            location.entry.as_deref().ok_or_else(|| HistoryError::NotFound(path.display().to_string()))?;
        let conn = sqlite::open_read_only(path)?;
        let row = db::sessions(&conn, Some(id))
            .map_err(|err| query_error(path, &err))?
            .into_iter()
            .next()
            .ok_or_else(|| HistoryError::NotFound(id.to_owned()))?;
        let rows = db::messages(&conn, id).map_err(|err| query_error(path, &err))?;
        let folded = fold::fold(&rows);
        let meta = summary(&row, path, &folded.transcript, folded.first_prompt);
        Ok(LoadedSession { meta, transcript: folded.transcript, skipped_lines: folded.skipped })
    }
}

impl HistorySource for HermesSource {
    fn agent_id(&self) -> &AgentId {
        &self.agent_id
    }

    fn watch_roots(&self) -> Vec<PathBuf> {
        match self.database() {
            // The `-wal` file changes on every write while the agent runs; the main file alone would not.
            Some(path) => vec![path.to_path_buf(), sqlite::wal_path(path)],
            None => Vec::new(),
        }
    }

    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError> {
        let Some(path) = self.database() else { return Ok(Vec::new()) };
        if !path.is_file() {
            return Ok(Vec::new());
        }
        let conn = sqlite::open_read_only(path)?;
        let rows = db::sessions(&conn, None).map_err(|err| query_error(path, &err))?;
        Ok(rows
            .iter()
            .filter(|row| row.n_messages > 0)
            .map(|row| ScanEntry { location: SourceLocation::entry(path, row.id.clone()), stamp: stamp(row) })
            .collect())
    }

    fn load(&self, location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        Self::read(location)
    }
}

/// `$HERMES_HOME` taken verbatim after trimming (Hermes does not expand `~` in it), else `~/.hermes`.
fn home(env: &SourceEnv) -> Option<PathBuf> {
    let configured =
        env.var("HERMES_HOME").and_then(|value| value.to_str()).map(str::trim).filter(|v| !v.is_empty());
    match configured {
        Some(value) => Some(PathBuf::from(value)),
        None => env.home().map(|home| home.join(".hermes")),
    }
}

fn query_error(path: &Path, err: &rusqlite::Error) -> HistoryError {
    HistoryError::io(path, std::io::Error::other(err.to_string()))
}

/// Epoch seconds as milliseconds; values outside `0..=EPOCH_MAX_SECS` (and NaN) are unreadable.
#[allow(clippy::cast_possible_truncation)]
fn secs_to_ms(secs: f64) -> Option<i64> {
    // INVARIANT: the range check bounds the value to about 4.2e12 milliseconds, well inside i64.
    (0.0..=EPOCH_MAX_SECS).contains(&secs).then(|| (secs * 1000.0).round() as i64)
}

/// The last activity in milliseconds: the newest active message, else `ended_at`, else the start.
fn updated_ms(row: &db::SessionRow) -> i64 {
    row.last_message
        .and_then(secs_to_ms)
        .or_else(|| row.ended_at.and_then(secs_to_ms))
        .or_else(|| row.started_at.and_then(secs_to_ms))
        .unwrap_or(0)
}

/// The stamp of a session: its active message count (`len`) and its last activity (`modified_ms`).
fn stamp(row: &db::SessionRow) -> SourceStamp {
    SourceStamp { len: u64::try_from(row.n_messages).unwrap_or(0), modified_ms: updated_ms(row) }
}

fn usage(row: &db::SessionRow) -> TokenUsage {
    let count = |value: Option<i64>| value.and_then(|value| u64::try_from(value).ok()).unwrap_or(0);
    TokenUsage {
        input_tokens: count(row.input_tokens),
        output_tokens: count(row.output_tokens),
        cache_read_tokens: count(row.cache_read_tokens),
        cache_write_tokens: count(row.cache_write_tokens),
    }
}

/// The summary of a session. The title is the name or generated title the session holds, else the first prompt.
/// `created_at_ms` is the start; a damaged start falls back to the last activity.
fn summary(
    row: &db::SessionRow,
    path: &Path,
    transcript: &Transcript,
    first_prompt: Option<String>,
) -> SessionMeta {
    let stamp = stamp(row);
    let title = row
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map(str::to_owned)
        .or(first_prompt);
    let mut models = Vec::new();
    if let Some(model) = row.model.as_deref() {
        push_unique_model(&mut models, model);
    }
    SessionMeta {
        key: SessionKey::new(AGENT_ID, row.id.clone()),
        title,
        cwd: row.cwd.clone(),
        git_branch: row.git_branch.clone(),
        models,
        created_at_ms: row.started_at.and_then(secs_to_ms).unwrap_or(stamp.modified_ms),
        updated_at_ms: stamp.modified_ms,
        message_count: fold::message_count(transcript),
        usage: usage(row),
        parent: row.parent_session_id.as_deref().map(|parent| SessionKey::new(AGENT_ID, parent)),
        location: SourceLocation::entry(path, row.id.clone()),
        stamp,
    }
}
