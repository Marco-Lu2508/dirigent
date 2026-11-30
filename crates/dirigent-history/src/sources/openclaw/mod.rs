// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! `OpenClaw`: one pi-style record tree per session under `<home>/.openclaw/agents/<agent>/sessions/`. Ported from
//! Codeg's `OpenClawParser` (`src-tauri/src/parsers/openclaw.rs`: tree 121-345, summaries 403-508, transcript
//! 509-716, helpers 911-1102).
//!
//! Files are `<session>.jsonl`, plus archives `<session>.jsonl.reset.<timestamp>`, which are listed as sessions of
//! their own with native id `<agent>/<session>@reset-<timestamp>`. A file can fork (a user edits an earlier prompt);
//! it is listed once, with its newest branch (the leaf whose last timestamp is latest), like the pi source. Files
//! whose records carry no `parentId` are one linear branch in file order. The native id of a session is
//! `<agent>/<session>`.
//!
//! Not ported: git branch (Codeg has none), per-branch conversation ids, Codeg's ACP session-id fallback in
//! `resolve_session`, error and compaction notices, stop reasons, edit diffs, context-window statistics and turn
//! durations. Sub-agent sessions have no parent link. Only `$HOME` locates the store; `OpenClaw` has no relocation
//! variable that this source reads (Codeg's `new()` uses the home directory only).

mod content;
mod fold;
mod index;
mod tools;
mod tree;

use std::path::{Path, PathBuf};

use dirigent_types::AgentId;

use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::jsonl;
use crate::meta::{SessionKey, SessionMeta, SourceLocation};
use crate::scan::{file_stamp, scan_files};
use crate::source::{HistorySource, LoadedSession, ScanEntry};

/// The agent id of `OpenClaw` (catalog id `openclaw`).
pub const AGENT_ID: &str = "openclaw";

/// Reads `OpenClaw`'s session files under `<home>/.openclaw/agents`.
#[derive(Debug, Clone)]
pub struct OpenClawSource {
    agent_id: AgentId,
    agents_dir: Option<PathBuf>,
    home: Option<PathBuf>,
}

impl OpenClawSource {
    /// Reads `~/.openclaw/agents` of the environment's home directory.
    #[must_use]
    pub fn new(env: &SourceEnv) -> Self {
        Self {
            agent_id: AgentId::new(AGENT_ID),
            agents_dir: env.home().map(|home| home.join(".openclaw").join("agents")),
            home: env.home().map(Path::to_path_buf),
        }
    }

    /// Reads the given `agents` directory. `~/` in working directories is left unexpanded, since no home is known.
    #[must_use]
    pub fn with_agents_dir(agents_dir: impl Into<PathBuf>) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), agents_dir: Some(agents_dir.into()), home: None }
    }

    /// The directory holding one subdirectory per agent.
    #[must_use]
    pub fn agents_dir(&self) -> Option<&Path> {
        self.agents_dir.as_deref()
    }

    /// Whether `path` is a session file: `<agents>/<agent>/sessions/<name>` with a session file name.
    fn is_session_file(&self, path: &Path) -> bool {
        let Some(agents) = self.agents_dir.as_deref() else { return false };
        let Some(sessions) = path.parent() else { return false };
        let Some(agent_dir) = sessions.parent() else { return false };
        sessions.file_name().and_then(|name| name.to_str()) == Some("sessions")
            && agent_dir.parent() == Some(agents)
            && identify(path).is_some()
    }

    /// Reads one session file. `collect` decides whether the transcript is built.
    fn read(&self, location: &SourceLocation, collect: bool) -> Result<LoadedSession, HistoryError> {
        let identity = match identify(&location.path) {
            Some(identity) if location.entry.is_none() && self.is_session_file(&location.path) => identity,
            _ => return Err(HistoryError::NotFound(location.path.display().to_string())),
        };
        let stamp = file_stamp(&location.path)?;
        let mut tree = tree::Tree::default();
        let stats = jsonl::read_file(&location.path, |record| tree.insert(record))?;
        // The index belongs to the agent directory; archives have no entry of their own.
        let agent_dir = location.path.parent().and_then(Path::parent).unwrap_or(location.path.as_path());
        let entry = if identity.reset.is_none() { index::lookup(agent_dir, &identity.session) } else { None };
        let folded = fold::fold(&tree, self.home.as_deref(), entry.as_ref(), collect);
        let updated_at_ms = entry
            .as_ref()
            .and_then(|known| known.updated_at_ms)
            .or(folded.last_ms)
            .unwrap_or(stamp.modified_ms);
        let meta = SessionMeta {
            key: SessionKey::new(self.agent_id.clone(), identity.native_id()),
            title: folded.title,
            cwd: folded.cwd,
            git_branch: None,
            models: folded.models,
            created_at_ms: folded.first_ms.unwrap_or(updated_at_ms),
            updated_at_ms,
            message_count: folded.message_count,
            usage: folded.usage,
            parent: None,
            location: location.clone(),
            stamp,
        };
        Ok(LoadedSession { meta, transcript: folded.transcript, skipped_lines: stats.skipped })
    }
}

/// The parts of a session file's location that name it.
struct Identity {
    agent: String,
    session: String,
    reset: Option<String>,
}

impl Identity {
    /// `<agent>/<session>`, or `<agent>/<session>@reset-<timestamp>` for an archive.
    fn native_id(&self) -> String {
        match &self.reset {
            Some(stamp) => format!("{}/{}@reset-{stamp}", self.agent, self.session),
            None => format!("{}/{}", self.agent, self.session),
        }
    }
}

/// Names a file in an agent's `sessions` directory: its agent directory, and its session id and reset stamp.
fn identify(path: &Path) -> Option<Identity> {
    let agent = path.parent()?.parent()?.file_name()?.to_str()?;
    let name = path.file_name()?.to_str()?;
    let (session, reset) = parse_file_name(name)?;
    Some(Identity { agent: agent.to_owned(), session: session.to_owned(), reset: reset.map(str::to_owned) })
}

/// `<session>.jsonl` gives `(session, None)`; an archive `<session>.jsonl.reset.<stamp>` gives
/// `(session, Some(stamp))`. Anything else (`sessions.json`, notes) is not a session.
fn parse_file_name(name: &str) -> Option<(&str, Option<&str>)> {
    if let Some(session) = name.strip_suffix(".jsonl") {
        return (!session.is_empty()).then_some((session, None));
    }
    let (session, stamp) = name.split_once(".jsonl.reset.")?;
    (!session.is_empty() && !stamp.is_empty()).then_some((session, Some(stamp)))
}

impl HistorySource for OpenClawSource {
    fn agent_id(&self) -> &AgentId {
        &self.agent_id
    }

    fn watch_roots(&self) -> Vec<PathBuf> {
        self.agents_dir.iter().cloned().collect()
    }

    /// Session files sit at depth two below `agents` (`<agent>/sessions/<file>`); nothing deeper is walked.
    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError> {
        let Some(agents) = &self.agents_dir else { return Ok(Vec::new()) };
        scan_files(agents, 2, &|path| self.is_session_file(path))
    }

    /// A changed session file maps to itself. Anything else, including `sessions.json`, asks for a rescan.
    fn locate(&self, changed: &Path) -> Option<SourceLocation> {
        let agents = self.agents_dir.as_deref()?;
        let mut parts = changed.strip_prefix(agents).ok()?.components();
        let agent = parts.next()?.as_os_str();
        if parts.next()?.as_os_str() != std::ffi::OsStr::new("sessions") {
            return None;
        }
        let file = parts.next()?.as_os_str();
        if parts.next().is_some() {
            return None;
        }
        let path = agents.join(agent).join("sessions").join(file);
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
