// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Google Antigravity: one SQLite trajectory per conversation, read from two trees under the Gemini home. The home
//! is `$GEMINI_HOME` (it names the `.gemini` directory itself, `~` expanded) or `~/.gemini`:
//!
//! - `antigravity-cli/conversations/<id>.db` is the CLI's own store (`agy acp`). Its title and workspace come from
//!   `antigravity-cli/conversation_summaries.db`.
//! - `antigravity-acp/conversations/<id>.db` is the legacy standalone server's store, read-only. Its working
//!   directory comes from the `<id>.meta` JSON sidecar.
//!
//! Each database has a `steps(idx, step_payload)` table of protobuf `gemini_coder.Step` messages. A zero-byte
//! database is a conversation that has not started and reads as empty. Ported from Codeg's `antigravity.rs`
//! (layout 1-193, list and get 1168-1288, trajectory and steps 1289-1556, cwd 1557-1680), reduced to what
//! Dirigent's transcript model shows; step projection is in `fold.rs` and the tool helpers in `tools.rs`.
//!
//! Deviations from the database rules: every conversation is its own file, so `scan` opens each file for its step
//! count (the stamp length) and `locate` maps a changed file to its session. Not ported: migration of legacy
//! sessions, `brain/` directories, the trajectory metadata blob, token usage, and sub-agent or skill details.

mod fold;
mod tools;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use dirigent_types::AgentId;
use rusqlite::Connection;

use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::meta::{SessionKey, SessionMeta, SourceLocation, SourceStamp, TokenUsage, push_unique_model};
use crate::proto::{first_bytes, first_str};
use crate::scan::{has_extension, scan_files};
use crate::source::{HistorySource, LoadedSession, ScanEntry};
use crate::sqlite;

/// The agent id of Google Antigravity.
pub const AGENT_ID: &str = "antigravity";

const CLI_DIR: &str = "antigravity-cli";
const LEGACY_DIR: &str = "antigravity-acp";
const CONVERSATIONS: &str = "conversations";
const SUMMARIES_DB: &str = "conversation_summaries.db";

/// Reads Antigravity's conversation databases.
#[derive(Debug, Clone)]
pub struct AntigravitySource {
    agent_id: AgentId,
    home: Option<PathBuf>,
}

impl AntigravitySource {
    /// Reads `$GEMINI_HOME` (an empty value counts as unset), else `~/.gemini`.
    #[must_use]
    pub fn new(env: &SourceEnv) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), home: gemini_home(env) }
    }

    /// Reads the given `.gemini` directory.
    #[must_use]
    pub fn with_home_dir(home: impl Into<PathBuf>) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), home: Some(home.into()) }
    }

    /// The `.gemini` directory this source reads.
    #[must_use]
    pub fn home_dir(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    /// The `conversations` directories, CLI first: a session in both trees is read from the CLI's copy.
    fn conversation_dirs(&self) -> Vec<PathBuf> {
        self.home
            .iter()
            .flat_map(|home| {
                [home.join(CLI_DIR).join(CONVERSATIONS), home.join(LEGACY_DIR).join(CONVERSATIONS)]
            })
            .collect()
    }

    /// Whether `path` is a conversation database directly inside one of the `conversations` directories.
    fn is_session_file(&self, path: &Path) -> bool {
        has_extension(path, "db")
            && path.parent().is_some_and(|parent| self.conversation_dirs().iter().any(|dir| dir == parent))
    }

    /// Whether `path` belongs to the legacy standalone server's tree.
    fn is_legacy(&self, path: &Path) -> bool {
        match (&self.home, path.parent()) {
            (Some(home), Some(parent)) => parent == home.join(LEGACY_DIR).join(CONVERSATIONS),
            _ => false,
        }
    }

    /// Reads one conversation database. `collect` decides whether the transcript is built.
    fn read(&self, location: &SourceLocation, collect: bool) -> Result<LoadedSession, HistoryError> {
        let path = &location.path;
        if location.entry.is_some() || !self.is_session_file(path) {
            return Err(HistoryError::NotFound(path.display().to_string()));
        }
        let conn = sqlite::open_read_only(path)?;
        let steps = read_steps(&conn, path)?;
        let models = read_models(&conn, path)?;
        let (folded, skipped) = fold::fold(&steps, collect);
        let (summary_title, cwd) = self.summary_of(path);
        let stamp = stamp_for(steps.len(), path);
        let updated_at_ms = folded.last_ms.unwrap_or(stamp.modified_ms);
        let native_id = path.file_stem().and_then(|stem| stem.to_str()).unwrap_or_default();
        let meta = SessionMeta {
            key: SessionKey::new(self.agent_id.clone(), native_id),
            title: summary_title.or(folded.title),
            cwd,
            git_branch: None,
            models,
            created_at_ms: folded.first_ms.unwrap_or(updated_at_ms),
            updated_at_ms,
            message_count: folded.message_count,
            usage: TokenUsage::default(),
            parent: None,
            location: location.clone(),
            stamp,
        };
        Ok(LoadedSession { meta, transcript: folded.transcript, skipped_lines: skipped })
    }

    /// Title and workspace of a session from the store that describes it: the CLI's summaries database, or the
    /// legacy sidecar. Missing or unreadable metadata reads as absent.
    fn summary_of(&self, path: &Path) -> (Option<String>, Option<String>) {
        if self.is_legacy(path) {
            return (None, read_sidecar_cwd(&path.with_extension("meta")));
        }
        let Some(cli_root) = path.parent().and_then(Path::parent) else {
            return (None, None);
        };
        read_summary(&cli_root.join(SUMMARIES_DB), path)
    }
}

impl HistorySource for AntigravitySource {
    fn agent_id(&self) -> &AgentId {
        &self.agent_id
    }

    fn watch_roots(&self) -> Vec<PathBuf> {
        self.home.iter().flat_map(|home| [home.join(CLI_DIR), home.join(LEGACY_DIR)]).collect()
    }

    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError> {
        let mut seen = HashSet::new();
        let mut found = Vec::new();
        for dir in self.conversation_dirs() {
            for entry in scan_files(&dir, 0, &|path| has_extension(path, "db"))? {
                let path = entry.location.path.clone();
                let Some(id) = path.file_stem().and_then(|stem| stem.to_str()).map(str::to_owned) else {
                    continue;
                };
                if !seen.insert(id) {
                    continue;
                }
                match sqlite::open_read_only(&path).and_then(|conn| step_count(&conn, &path)) {
                    Ok(count) => {
                        found.push(ScanEntry { location: entry.location, stamp: stamp_for(count, &path) });
                    }
                    Err(err) => {
                        tracing::warn!(path = %path.display(), error = %err, "cannot read antigravity conversation");
                    }
                }
            }
        }
        Ok(found)
    }

    /// A database or its `-wal` / `-shm` file maps to the database itself.
    fn locate(&self, changed: &Path) -> Option<SourceLocation> {
        let name = changed.file_name()?.to_str()?;
        let base = name.strip_suffix("-wal").or_else(|| name.strip_suffix("-shm")).unwrap_or(name);
        let path = changed.with_file_name(base);
        self.is_session_file(&path).then(|| SourceLocation::file(path))
    }

    fn read_meta(&self, entry: &ScanEntry) -> Result<Option<SessionMeta>, HistoryError> {
        let loaded = self.read(&entry.location, false)?;
        Ok((loaded.meta.message_count > 0).then_some(loaded.meta))
    }

    fn load(&self, location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        self.read(location, true)
    }
}

/// `$GEMINI_HOME` when set and non-empty (tilde expanded), else `~/.gemini`.
fn gemini_home(env: &SourceEnv) -> Option<PathBuf> {
    match env.var("GEMINI_HOME").filter(|value| !value.is_empty()) {
        Some(value) => Some(env.expand_tilde(value)),
        None => env.home().map(|home| home.join(".gemini")),
    }
}

fn db_error(path: &Path, err: &rusqlite::Error) -> HistoryError {
    HistoryError::io(path, std::io::Error::other(err.to_string()))
}

/// Rows in `steps`, in order. A database without the table (a conversation not yet started) has none.
fn read_steps(conn: &Connection, path: &Path) -> Result<Vec<(i64, Vec<u8>)>, HistoryError> {
    if sqlite::columns(conn, "steps").is_none() {
        return Ok(Vec::new());
    }
    let mut statement = conn
        .prepare("SELECT idx, step_payload FROM steps ORDER BY idx")
        .map_err(|err| db_error(path, &err))?;
    let rows = statement
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?)))
        .map_err(|err| db_error(path, &err))?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|err| db_error(path, &err))
}

/// The number of steps, read with one count query.
fn step_count(conn: &Connection, path: &Path) -> Result<usize, HistoryError> {
    if sqlite::columns(conn, "steps").is_none() {
        return Ok(0);
    }
    let count: i64 = conn
        .query_row("SELECT count(*) FROM steps", [], |row| row.get(0))
        .map_err(|err| db_error(path, &err))?;
    Ok(usize::try_from(count).unwrap_or(0))
}

/// The stamp of a conversation: its step count and the newest change to its file.
fn stamp_for(steps: usize, path: &Path) -> SourceStamp {
    let modified_ms = sqlite::database_stamp(path).map_or(0, |stamp| stamp.modified_ms);
    SourceStamp { len: u64::try_from(steps).unwrap_or(u64::MAX), modified_ms }
}

/// Models named by the conversation's `gen_metadata` rows (`request.model_name`), each once.
fn read_models(conn: &Connection, path: &Path) -> Result<Vec<String>, HistoryError> {
    let mut models = Vec::new();
    if sqlite::columns(conn, "gen_metadata").is_none() {
        return Ok(models);
    }
    let mut statement =
        conn.prepare("SELECT data FROM gen_metadata ORDER BY idx").map_err(|err| db_error(path, &err))?;
    let blobs =
        statement.query_map([], |row| row.get::<_, Vec<u8>>(0)).map_err(|err| db_error(path, &err))?;
    for blob in blobs.flatten() {
        let request = first_bytes(&blob, 3);
        if let Some(name) = request.and_then(|request| first_str(request, 28)).filter(|name| !name.is_empty())
        {
            push_unique_model(&mut models, name);
        }
    }
    Ok(models)
}

/// The title and workspace of one conversation in the CLI's summaries database. Missing columns read as absent.
fn read_summary(summaries: &Path, conversation: &Path) -> (Option<String>, Option<String>) {
    if !summaries.is_file() {
        return (None, None);
    }
    let Some(id) = conversation.file_stem().and_then(|stem| stem.to_str()) else {
        return (None, None);
    };
    let Ok(conn) = sqlite::open_read_only(summaries) else {
        return (None, None);
    };
    let Some(columns) = sqlite::columns(&conn, "conversation_summaries") else {
        return (None, None);
    };
    let title = column_for(&conn, &columns, "title", id).filter(|title| !title.trim().is_empty());
    let workspace = column_for(&conn, &columns, "workspace_uris", id)
        .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
        .and_then(|uris| uris.into_iter().next())
        .map(|uri| uri.strip_prefix("file://").map_or_else(|| uri.clone(), str::to_owned))
        .filter(|cwd| !cwd.is_empty());
    (title, workspace)
}

/// One text column of a summaries row, when the column exists.
fn column_for(conn: &Connection, columns: &HashSet<String>, column: &str, id: &str) -> Option<String> {
    if !columns.contains(column) {
        return None;
    }
    let sql = format!("SELECT {column} FROM conversation_summaries WHERE conversation_id = ?1");
    conn.query_row(&sql, [id], |row| row.get::<_, Option<String>>(0)).ok().flatten()
}

/// The `cwd` of a legacy `<id>.meta` sidecar.
fn read_sidecar_cwd(meta: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(meta).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    value
        .get("cwd")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|cwd| !cwd.is_empty())
        .map(str::to_owned)
}
