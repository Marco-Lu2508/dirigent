// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Claude Code: one JSONL file per session under `<config>/projects/<encoded-cwd>/<session-id>.jsonl`, where
//! `<config>` is `$CLAUDE_CONFIG_DIR` or `~/.claude`. Ported from Codeg's `ClaudeParser`
//! (`src-tauri/src/parsers/claude.rs`, lines 1251-1310 and 1680-1801).
//!
//! Not ported (follow-up work, see `docs/plans/P1-history.md`): sub-agent transcripts under
//! `<session-id>/subagents/`, `/clear` roll-over chains, rewound branches, background-task cards and `/goal`
//! cards.

mod assistant;
mod builder;
mod records;
mod tools;
pub(crate) mod turns;

use std::path::{Path, PathBuf};

use dirigent_types::AgentId;
use serde_json::Value;

use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::jsonl;
use crate::meta::{SessionKey, SessionMeta, SourceLocation, SourceStamp};
use crate::scan::{file_stamp, has_extension, scan_files};
use crate::source::{HistorySource, LoadedSession, ScanEntry};

/// The agent id of Claude Code.
pub const AGENT_ID: &str = "claude-code";

/// Reads Claude Code's session files.
#[derive(Debug, Clone)]
pub struct ClaudeCodeSource {
    agent_id: AgentId,
    projects_dir: Option<PathBuf>,
}

impl ClaudeCodeSource {
    /// Reads `$CLAUDE_CONFIG_DIR/projects`, else `~/.claude/projects`.
    #[must_use]
    pub fn new(env: &SourceEnv) -> Self {
        let projects_dir =
            env.dir_or_home("CLAUDE_CONFIG_DIR", ".claude").map(|config| config.join("projects"));
        Self { agent_id: AgentId::new(AGENT_ID), projects_dir }
    }

    /// Reads the given `projects` directory.
    #[must_use]
    pub fn with_projects_dir(projects_dir: impl Into<PathBuf>) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), projects_dir: Some(projects_dir.into()) }
    }

    /// The directory holding one subdirectory per working directory.
    #[must_use]
    pub fn projects_dir(&self) -> Option<&Path> {
        self.projects_dir.as_deref()
    }

    /// Whether `path` is `<projects>/<project>/<session>.jsonl`.
    fn is_session_file(&self, path: &Path) -> bool {
        self.projects_dir
            .as_deref()
            .is_some_and(|projects| path.parent().and_then(Path::parent) == Some(projects))
            && has_extension(path, "jsonl")
    }

    /// Reads one session file. `collect` decides whether the transcript is built.
    fn read(&self, location: &SourceLocation, collect: bool) -> Result<LoadedSession, HistoryError> {
        if location.entry.is_some() || !self.is_session_file(&location.path) {
            return Err(HistoryError::NotFound(location.path.display().to_string()));
        }
        let stamp = file_stamp(&location.path)?;
        let mut builder = builder::Builder::new(collect);
        let stats = jsonl::read_file(&location.path, |record| builder.feed(&record))?;
        Ok(assemble(&self.agent_id, location, stamp, builder.finish(), stats.skipped))
    }
}

/// Folds records that the caller has already read and ordered (file order, sidechains and abandoned branches
/// removed) into a session, with the same rules as [`ClaudeCodeSource`]. Used by sources that share Claude
/// Code's record shape, such as Qoder, which must pick the branch of a conversation graph before folding.
pub(crate) fn build_session(
    agent_id: &AgentId,
    location: &SourceLocation,
    stamp: SourceStamp,
    records: &[Value],
    skipped: u32,
    collect: bool,
) -> LoadedSession {
    let mut builder = builder::Builder::new(collect);
    for record in records {
        builder.feed(record);
    }
    assemble(agent_id, location, stamp, builder.finish(), skipped)
}

/// Turns a finished pass into the session's summary and transcript.
fn assemble(
    agent_id: &AgentId,
    location: &SourceLocation,
    stamp: SourceStamp,
    finished: builder::Finished,
    skipped: u32,
) -> LoadedSession {
    let native_id = location.path.file_stem().and_then(|stem| stem.to_str()).unwrap_or_default();
    let cwd = finished.cwd.or_else(|| {
        let dir = location.path.parent()?.file_name()?.to_str()?;
        Some(decode_project_dir(dir))
    });
    let updated_at_ms = finished.last_ms.unwrap_or(stamp.modified_ms);
    let meta = SessionMeta {
        key: SessionKey::new(agent_id.clone(), native_id),
        title: finished.title,
        cwd,
        git_branch: finished.git_branch,
        models: finished.models,
        created_at_ms: finished.first_ms.unwrap_or(updated_at_ms),
        updated_at_ms,
        message_count: finished.message_count,
        usage: finished.usage,
        parent: None,
        location: location.clone(),
        stamp,
    };
    LoadedSession { meta, transcript: finished.transcript, skipped_lines: skipped }
}

/// Claude Code names a project directory after the working directory with every `/` (and `.`) replaced by `-`.
/// The encoding loses information, so this is only a fallback for files that never recorded their `cwd`.
fn decode_project_dir(name: &str) -> String {
    name.replace('-', "/")
}

impl HistorySource for ClaudeCodeSource {
    fn agent_id(&self) -> &AgentId {
        &self.agent_id
    }

    fn watch_roots(&self) -> Vec<PathBuf> {
        self.projects_dir.iter().cloned().collect()
    }

    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError> {
        let Some(projects) = &self.projects_dir else { return Ok(Vec::new()) };
        scan_files(projects, 1, &|path| self.is_session_file(path))
    }

    /// A session file maps to itself; anything inside `<project>/<session-id>/` (sub-agent transcripts, tool
    /// results) maps to the session file next to that directory.
    fn locate(&self, changed: &Path) -> Option<SourceLocation> {
        let projects = self.projects_dir.as_deref()?;
        let relative = changed.strip_prefix(projects).ok()?;
        let mut parts = relative.components();
        let project = parts.next()?.as_os_str();
        let second = Path::new(parts.next()?.as_os_str());
        let session_file = if parts.next().is_none() {
            has_extension(second, "jsonl").then(|| second.to_path_buf())?
        } else {
            second.with_extension("jsonl")
        };
        Some(SourceLocation::file(projects.join(project).join(session_file)))
    }

    fn read_meta(&self, entry: &ScanEntry) -> Result<Option<SessionMeta>, HistoryError> {
        let loaded = self.read(&entry.location, false)?;
        Ok((loaded.meta.message_count > 0).then_some(loaded.meta))
    }

    fn load(&self, location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        self.read(location, true)
    }
}
