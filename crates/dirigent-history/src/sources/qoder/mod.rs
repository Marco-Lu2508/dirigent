// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Qoder: one JSONL file per session under `<config>/projects/<encoded-cwd>/<session-id>.jsonl`, where `<config>` is
//! `$QODER_CONFIG_DIR`, else `$QODER_CLI_HOME/.qoder`, else `~/.qoder`. Ported from Codeg's Qoder parser
//! (`src-tauri/src/parsers/qoder.rs`, lines 65-129 for the store and 447-635 for the branch, see [`branch`]).
//!
//! The file is Claude Code's record envelope plus Qoder's bookkeeping records (`runtime-config`, `active-leaf`,
//! `last-prompt`, `token-stats`, `content-replacement`, `mode`, `tag`, `workspace-directories`). The conversation is
//! a graph; the shown records are the active branch, which is folded by the Claude builder
//! ([`crate::sources::claude::build_session`]). Claude's builder ignores the bookkeeping records it does not know.
//!
//! Qoder reports OpenAI-shaped usage: cached tokens are already inside `input_tokens`. Before the Claude builder
//! counts usage, each assistant record's `input_tokens` has its cache read and cache write subtracted (Codeg's
//! `qoder_turn_usage`, qoder.rs 325-335), so cached tokens are counted once, as cache reads.
//!
//! Not ported (follow-up work): the `ask` envelope rewriting, the context-usage ratio and the `token-stats` prompt
//! count, sub-agent transcripts under `<session-id>/subagents/`.

mod branch;

use std::path::{Path, PathBuf};

use dirigent_types::AgentId;
use serde_json::Value;

use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::jsonl;
use crate::meta::{SourceLocation, SourceStamp};
use crate::scan::{file_stamp, has_extension, scan_files};
use crate::source::{HistorySource, LoadedSession, ScanEntry};
use crate::sources::claude;

/// The agent id of Qoder.
pub const AGENT_ID: &str = "qoder";

/// Reads Qoder's session files.
#[derive(Debug, Clone)]
pub struct QoderSource {
    agent_id: AgentId,
    projects_dir: Option<PathBuf>,
}

impl QoderSource {
    /// Reads the `projects` directory of the Qoder config dir resolved from `env`.
    #[must_use]
    pub fn new(env: &SourceEnv) -> Self {
        Self {
            agent_id: AgentId::new(AGENT_ID),
            projects_dir: config_dir(env).map(|dir| dir.join("projects")),
        }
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
        let stamp: SourceStamp = file_stamp(&location.path)?;
        let mut records = Vec::new();
        let stats = jsonl::read_file(&location.path, |record| records.push(record))?;
        let mut shown = branch::active_records(&records);
        for record in &mut shown {
            correct_usage(record);
        }
        Ok(claude::build_session(&self.agent_id, location, stamp, &shown, stats.skipped, collect))
    }
}

/// Rewrites a record's `message.usage.input_tokens` to exclude the cached tokens it contains (Codeg
/// `qoder_turn_usage`). Saturating: a cached count above the prompt total clamps to zero instead of wrapping.
fn correct_usage(record: &mut Value) {
    let Some(usage) = record.pointer_mut("/message/usage") else { return };
    let count = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
    let Some(input) = usage.get("input_tokens").and_then(Value::as_u64) else { return };
    let cached = count("cache_read_input_tokens").saturating_add(count("cache_creation_input_tokens"));
    let corrected = input.saturating_sub(cached);
    usage["input_tokens"] = Value::from(corrected);
}

/// The Qoder config directory: `QODER_CONFIG_DIR`, else `QODER_CLI_HOME/.qoder`, else `~/.qoder`.
/// Empty variables count as unset. `None` when nothing is set and the home directory is unknown.
fn config_dir(env: &SourceEnv) -> Option<PathBuf> {
    if let Some(dir) = env.var("QODER_CONFIG_DIR").filter(|value| !value.is_empty()) {
        return Some(env.expand_tilde(dir));
    }
    let root = match env.var("QODER_CLI_HOME").filter(|value| !value.is_empty()) {
        Some(home) => Some(env.expand_tilde(home)),
        None => env.home().map(Path::to_path_buf),
    };
    root.map(|root| root.join(".qoder"))
}

impl HistorySource for QoderSource {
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

    /// A session file maps to itself; anything inside `<project>/<session-id>/` maps to the session file beside it.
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

    fn read_meta(&self, entry: &ScanEntry) -> Result<Option<crate::meta::SessionMeta>, HistoryError> {
        let loaded = self.read(&entry.location, false)?;
        Ok((loaded.meta.message_count > 0).then_some(loaded.meta))
    }

    fn load(&self, location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        self.read(location, true)
    }
}
