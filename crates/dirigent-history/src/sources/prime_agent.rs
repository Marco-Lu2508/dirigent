// Derived from Prime Agent (MIT), https://github.com/PrimeIntellect-ai/prime-agent -- session layout and discovery
// adapted to Rust (pa-types/src/session.rs, pa-core/src/session/discovery.rs). Copyright (c) 2025-2026 Prime
// Intellect Ltd. Built on the pi-format core in `pi_family`, which is ported from Codeg (Apache-2.0).
//! Prime Agent: pi-format JSONL sessions under `<agent dir>/sessions`, where `<agent dir>` is
//! `PRIME_AGENT_CODING_AGENT_DIR` (tilde expanded), else `~/.prime/agent`.
//!
//! Two layouts are read, and both are found by the same recursive scan:
//! - the current flat layout, `sessions/<uuidv7>.jsonl` (the primary one);
//! - the older per-cwd layout, `sessions/<encoded cwd>/<timestamp>_<uuid>.jsonl`, the pi bucket format.
//!
//! The header adds `parentSession` (the session this one was forked from, which becomes the `parent`) and
//! `git.branch` (read by the family fold). Other entry types written by Prime (`tool_started`, `tool_progress`,
//! `session_state`, `git_state`, `child_usage_attributed`, `service_tier_change`) are not conversation records and
//! are ignored by the fold. The wire-level session types of `pa-types` are not used: the workspace has no
//! `pa-types` dependency, so records are read as `serde_json::Value` and unknown kinds stay non-fatal.
//!
//! Not ported: the daemon's session-selector logic (`--resume`), the header-scan cache, and the `session-artifacts`
//! directory. The `cwd` fallback for a file without a header cwd is its bucket name, as in pi, and is absent for a
//! flat-layout file.

use std::path::{Path, PathBuf};

use dirigent_types::AgentId;

use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::meta::{SessionKey, SessionMeta, SourceLocation};
use crate::scan::{file_stamp, has_extension, scan_files};
use crate::source::{HistorySource, LoadedSession, ScanEntry};
use crate::sources::pi_family::{self, tree};

/// The agent id of Prime Agent (the catalog id, `prime-agent`).
pub const AGENT_ID: &str = "prime-agent";

/// Reads Prime Agent's session files, flat and per-cwd.
#[derive(Debug, Clone)]
pub struct PrimeAgentSource {
    agent_id: AgentId,
    sessions_dir: Option<PathBuf>,
}

impl PrimeAgentSource {
    /// Resolves `<agent dir>/sessions` from `env` (see the module doc); without a home and without the variable,
    /// the source is empty.
    #[must_use]
    pub fn new(env: &SourceEnv) -> Self {
        let sessions_dir =
            env.dir_or_home("PRIME_AGENT_CODING_AGENT_DIR", ".prime/agent").map(|dir| dir.join("sessions"));
        Self { agent_id: AgentId::new(AGENT_ID), sessions_dir }
    }

    /// Reads the given sessions directory (flat, bucketed, or both).
    #[must_use]
    pub fn with_sessions_dir(sessions_dir: impl Into<PathBuf>) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), sessions_dir: Some(sessions_dir.into()) }
    }

    /// The directory the source reads.
    #[must_use]
    pub fn sessions_dir(&self) -> Option<&Path> {
        self.sessions_dir.as_deref()
    }

    /// Whether `path` is a session file below the sessions directory, at any depth.
    fn is_session_file(&self, path: &Path) -> bool {
        self.sessions_dir.as_deref().is_some_and(|root| path.starts_with(root))
            && has_extension(path, "jsonl")
    }

    /// The header cwd, else the bucket name of a per-cwd file. A flat-layout file has no bucket.
    fn fallback_cwd(&self, path: &Path) -> Option<String> {
        let root = self.sessions_dir.as_deref()?;
        let dir = path.parent()?;
        if dir == root {
            return None;
        }
        let name = dir.file_name()?.to_str()?;
        Some(decode_bucket(name))
    }

    /// Reads one session file. `collect` decides whether the transcript is built.
    fn read(&self, location: &SourceLocation, collect: bool) -> Result<LoadedSession, HistoryError> {
        if location.entry.is_some() || !self.is_session_file(&location.path) {
            return Err(HistoryError::NotFound(location.path.display().to_string()));
        }
        let stamp = file_stamp(&location.path)?;
        let session = tree::read_session(&location.path)?;
        let folded = pi_family::fold(&session, collect);
        let native_id = header_text(&session, "id").unwrap_or_else(|| fallback_id(&location.path));
        let parent = header_text(&session, "parentSession")
            .map(|link| SessionKey::new(self.agent_id.clone(), continued_id(&link)));
        let cwd = folded.cwd.or_else(|| self.fallback_cwd(&location.path));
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
            parent,
            location: location.clone(),
            stamp,
        };
        Ok(LoadedSession { meta, transcript: folded.transcript, skipped_lines: session.skipped })
    }
}

/// A trimmed, non-empty string field of the session header.
fn header_text(session: &tree::Session, key: &str) -> Option<String> {
    session.header.as_ref().and_then(|header| pi_family::non_empty_str(header, key))
}

/// The session a `parentSession` link names: a session id, or a session file path (its uuid is the id).
fn continued_id(link: &str) -> String {
    let is_path = link.contains('/')
        || Path::new(link).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("jsonl"));
    if is_path { fallback_id(Path::new(link)) } else { link.to_owned() }
}

/// The filename's uuid (after the first `_`), else the whole stem: used when the header has no id. A flat file is
/// named by its id, so its stem is the id.
fn fallback_id(path: &Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    stem.split_once('_')
        .map(|(_, uuid)| uuid.to_owned())
        .filter(|uuid| !uuid.is_empty())
        .unwrap_or_else(|| stem.to_owned())
}

/// `--home-dev-demo--` is the bucket for `/home/dev/demo`. Lossy, so only a fallback for a file whose header has no
/// `cwd`; the header is authoritative.
fn decode_bucket(name: &str) -> String {
    let inner = name.strip_prefix("--").and_then(|rest| rest.strip_suffix("--")).unwrap_or(name);
    format!("/{}", inner.replace('-', "/"))
}

impl HistorySource for PrimeAgentSource {
    fn agent_id(&self) -> &AgentId {
        &self.agent_id
    }

    fn watch_roots(&self) -> Vec<PathBuf> {
        self.sessions_dir.iter().cloned().collect()
    }

    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError> {
        let Some(root) = &self.sessions_dir else { return Ok(Vec::new()) };
        // Any depth: the flat layout sits at the root, the older layout one bucket below it.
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
