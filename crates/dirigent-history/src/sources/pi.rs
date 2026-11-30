// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! pi (pi.dev): one JSONL file per session under `<sessions>/--<cwd>--/<timestamp>_<uuid>.jsonl`, where
//! `<sessions>` is `PI_CODING_AGENT_SESSION_DIR`, else an absolute `sessionDir` in `<agent dir>/settings.json`,
//! else `<agent dir>/sessions`, and `<agent dir>` is `PI_CODING_AGENT_DIR` or `~/.pi/agent`. Ported from Codeg's
//! `PiParser` (`parsers/pi.rs` 50-120, 199-277, 373-400). The format and the tree walk live in [`crate::sources::pi_family`].
//!
//! Not ported: the `--session-dir` flag (Codeg never passes it either), the per-model context-window table, and
//! pi-acp's name heuristic (see `pi_family`). A relative `sessionDir` is ignored, as in Codeg: pi resolves it against
//! the workspace it runs in, which this reader cannot know.

use std::path::{Path, PathBuf};

use dirigent_types::AgentId;

use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::meta::{SessionKey, SessionMeta, SourceLocation};
use crate::scan::{file_stamp, has_extension, scan_files};
use crate::source::{HistorySource, LoadedSession, ScanEntry};
use crate::sources::pi_family::{self, tree};

/// The agent id of pi.
pub const AGENT_ID: &str = "pi";

/// Reads pi's session files.
#[derive(Debug, Clone)]
pub struct PiSource {
    agent_id: AgentId,
    sessions_dir: Option<PathBuf>,
}

impl PiSource {
    /// Resolves the sessions directory from `env` (see the module doc for the order).
    #[must_use]
    pub fn new(env: &SourceEnv) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), sessions_dir: resolve_sessions_dir(env) }
    }

    /// Reads the given sessions directory (flat or bucketed, as pi writes it).
    #[must_use]
    pub fn with_sessions_dir(sessions_dir: impl Into<PathBuf>) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), sessions_dir: Some(sessions_dir.into()) }
    }

    /// The directory the sources read.
    #[must_use]
    pub fn sessions_dir(&self) -> Option<&Path> {
        self.sessions_dir.as_deref()
    }

    /// Whether `path` is a session file below the sessions directory (any depth: the custom flat layout and the
    /// bucketed default both count).
    fn is_session_file(&self, path: &Path) -> bool {
        self.sessions_dir.as_deref().is_some_and(|root| path.starts_with(root))
            && has_extension(path, "jsonl")
    }

    /// Reads one session file. `collect` decides whether the transcript is built.
    fn read(&self, location: &SourceLocation, collect: bool) -> Result<LoadedSession, HistoryError> {
        if location.entry.is_some() || !self.is_session_file(&location.path) {
            return Err(HistoryError::NotFound(location.path.display().to_string()));
        }
        let stamp = file_stamp(&location.path)?;
        let session = tree::read_session(&location.path)?;
        let folded = pi_family::fold(&session, collect);
        let native_id = session
            .header
            .as_ref()
            .and_then(|header| header.get("id").and_then(serde_json::Value::as_str))
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map_or_else(|| fallback_id(&location.path), str::to_owned);
        let cwd = folded.cwd.or_else(|| {
            let dir = location.path.parent()?.file_name()?.to_str()?;
            Some(decode_bucket(dir))
        });
        let updated_at_ms = folded.last_ms.unwrap_or(stamp.modified_ms);
        let meta = SessionMeta {
            key: SessionKey::new(self.agent_id.clone(), native_id),
            title: folded.title,
            cwd,
            git_branch: folded.git_branch,
            models: folded.models,
            created_at_ms: folded.first_ms.unwrap_or(updated_at_ms),
            updated_at_ms,
            message_count: folded.message_count,
            usage: folded.usage,
            parent: None,
            location: location.clone(),
            stamp,
        };
        Ok(LoadedSession { meta, transcript: folded.transcript, skipped_lines: session.skipped })
    }
}

/// `--home-dev-demo--` is the bucket for `/home/dev/demo`. Lossy, so only a fallback for a file whose header has no
/// `cwd`; the header is authoritative.
fn decode_bucket(name: &str) -> String {
    let inner = name.strip_prefix("--").and_then(|rest| rest.strip_suffix("--")).unwrap_or(name);
    format!("/{}", inner.replace('-', "/"))
}

/// The filename's uuid (after the first `_`), else the whole stem: used when the header has no id.
fn fallback_id(path: &Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    stem.split_once('_')
        .map(|(_, uuid)| uuid.to_owned())
        .filter(|uuid| !uuid.is_empty())
        .unwrap_or_else(|| stem.to_owned())
}

/// The sessions directory of `env`: `PI_CODING_AGENT_SESSION_DIR`, else an absolute `sessionDir` of
/// `<agent dir>/settings.json`, else `<agent dir>/sessions`.
fn resolve_sessions_dir(env: &SourceEnv) -> Option<PathBuf> {
    if let Some(dir) = env.var("PI_CODING_AGENT_SESSION_DIR") {
        return Some(env.expand_tilde(dir));
    }
    let agent_dir = agent_dir(env)?;
    Some(session_dir_from_settings(env, &agent_dir).unwrap_or_else(|| agent_dir.join("sessions")))
}

/// `PI_CODING_AGENT_DIR` (tilde expanded), else `~/.pi/agent`. `None` without a home directory and without the variable.
fn agent_dir(env: &SourceEnv) -> Option<PathBuf> {
    env.dir_or_home("PI_CODING_AGENT_DIR", ".pi/agent")
}

/// `sessionDir` from `<agent dir>/settings.json`, only when it is absolute after tilde expansion. A relative value
/// would be resolved against the workspace pi runs in, which this reader cannot know, so it is ignored.
fn session_dir_from_settings(env: &SourceEnv, agent_dir: &Path) -> Option<PathBuf> {
    let raw = std::fs::read_to_string(agent_dir.join("settings.json")).ok()?;
    let settings: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let configured = settings.get("sessionDir").and_then(serde_json::Value::as_str).map(str::trim)?;
    if configured.is_empty() {
        return None;
    }
    let expanded = env.expand_tilde(std::ffi::OsStr::new(configured));
    expanded.is_absolute().then_some(expanded)
}

impl HistorySource for PiSource {
    fn agent_id(&self) -> &AgentId {
        &self.agent_id
    }

    fn watch_roots(&self) -> Vec<PathBuf> {
        self.sessions_dir.iter().cloned().collect()
    }

    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError> {
        let Some(root) = &self.sessions_dir else { return Ok(Vec::new()) };
        // Any depth: a custom sessionDir is flat, the default is one bucket per cwd.
        scan_files(root, usize::MAX, &|path| has_extension(path, "jsonl"))
    }

    fn locate(&self, changed: &Path) -> Option<SourceLocation> {
        self.is_session_file(changed).then(|| SourceLocation::file(changed))
    }

    fn read_meta(&self, entry: &ScanEntry) -> Result<Option<SessionMeta>, HistoryError> {
        let loaded = self.read(&entry.location, false)?;
        Ok((loaded.meta.message_count > 0).then_some(loaded.meta))
    }

    fn load(&self, location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        self.read(location, true)
    }
}
