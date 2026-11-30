// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! oh-my-pi (a pi fork): pi-format JSONL sessions under `~/.omp/agent/sessions/<encoded cwd>/<timestamp>_<uuid>.jsonl`.
//! The tree walk, the entry mapping and usage come from [`crate::sources::pi_family`], the same core as
//! [`crate::sources::pi`]. This module adds the two oh-my-pi specifics: the fixed-width title slot (a
//! `type: "title"` record near the top of the file, whose `title` is the current title) and the `continuationOf`
//! header link, which names the session a file continues and becomes the session's `parent`.
//!
//! Reference: there is no Codeg parser for oh-my-pi. The reference is the oh-my-pi session documentation,
//! `docs/session.md` and `docs/session-switching-and-recent-listing.md` in github.com/can1357/oh-my-pi, read at
//! main commit 4e40d6f30ffafd1aa7c2dbefb93a12838698bbde (the head of main when fetched). The file header keeps
//! the Codeg line because the code it builds on, `pi_family`, is ported from Codeg.
//!
//! Not ported: the `history.db` title index (titles come from the file only), the hashed bucket migration, the
//! blob store and the strip and compression phases (their output is still a valid pi-format file), the
//! `title_change` audit entries (the slot already holds the current title), and resolving a continuation to the
//! copy with the newest turn: each file is listed as its own session. The store has no relocation variable named
//! in the plan, so only the home default is resolved.

use std::path::{Path, PathBuf};

use dirigent_types::AgentId;
use serde_json::Value;

use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::meta::{SessionKey, SessionMeta, SourceLocation};
use crate::scan::{file_stamp, has_extension, scan_files};
use crate::source::{HistorySource, LoadedSession, ScanEntry};
use crate::sources::pi_family::{self, tree};

/// The agent id of oh-my-pi.
pub const AGENT_ID: &str = "oh-my-pi";

/// Reads oh-my-pi's session files.
#[derive(Debug, Clone)]
pub struct OhMyPiSource {
    agent_id: AgentId,
    sessions_dir: Option<PathBuf>,
}

impl OhMyPiSource {
    /// Resolves `~/.omp/agent/sessions` from the home directory of `env`; without a home, the source is empty.
    #[must_use]
    pub fn new(env: &SourceEnv) -> Self {
        let sessions_dir = env.home().map(|home| home.join(".omp/agent/sessions"));
        Self { agent_id: AgentId::new(AGENT_ID), sessions_dir }
    }

    /// Reads the given sessions directory (one bucket per cwd, as oh-my-pi writes it).
    #[must_use]
    pub fn with_sessions_dir(sessions_dir: impl Into<PathBuf>) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), sessions_dir: Some(sessions_dir.into()) }
    }

    /// The directory the source reads.
    #[must_use]
    pub fn sessions_dir(&self) -> Option<&Path> {
        self.sessions_dir.as_deref()
    }

    /// Whether `path` is a session file below the sessions directory.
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
        let native_id = header_text(&session, "id").unwrap_or_else(|| fallback_id(&location.path));
        // Title precedence: the slot (the current title), then the header's title, then pi's own rule
        // (the newest `session_info` name, else the first prompt).
        let title = title_slot(&session).or_else(|| header_text(&session, "title")).or(folded.title);
        let parent = header_text(&session, "continuationOf")
            .map(|link| SessionKey::new(self.agent_id.clone(), continued_id(&link)));
        let updated_at_ms = folded.last_ms.unwrap_or(stamp.modified_ms);
        let meta = SessionMeta {
            key: SessionKey::new(self.agent_id.clone(), native_id),
            title,
            cwd: folded.cwd,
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

/// The `title` of the first `type: "title"` record (the fixed-width slot). The record has no `id`, so the tree
/// walk keeps it and the fold ignores it; only this reader looks at it.
fn title_slot(session: &tree::Session) -> Option<String> {
    session
        .entries
        .iter()
        .find(|value| value.get("type").and_then(Value::as_str) == Some("title"))
        .and_then(|value| pi_family::non_empty_str(value, "title"))
}

/// The session a `continuationOf` link names: a session id, or a session file path (its uuid is the id).
fn continued_id(link: &str) -> String {
    let is_path = link.contains('/')
        || Path::new(link).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("jsonl"));
    if is_path { fallback_id(Path::new(link)) } else { link.to_owned() }
}

/// The filename's uuid (after the first `_`), else the whole stem: used when the header has no id.
fn fallback_id(path: &Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    stem.split_once('_')
        .map(|(_, uuid)| uuid.to_owned())
        .filter(|uuid| !uuid.is_empty())
        .unwrap_or_else(|| stem.to_owned())
}

impl HistorySource for OhMyPiSource {
    fn agent_id(&self) -> &AgentId {
        &self.agent_id
    }

    fn watch_roots(&self) -> Vec<PathBuf> {
        self.sessions_dir.iter().cloned().collect()
    }

    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError> {
        let Some(root) = &self.sessions_dir else { return Ok(Vec::new()) };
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
