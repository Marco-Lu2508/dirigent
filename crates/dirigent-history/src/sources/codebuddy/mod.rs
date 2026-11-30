// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! `CodeBuddy`: one JSONL file per session under `<config>/projects/<encoded-cwd>/<session-id>.jsonl`, where `<config>` is
//! `$CODEBUDDY_CONFIG_DIR` or `~/.codebuddy`. The directory layout is Claude Code's; the records are not: they are
//! `OpenAI` Agents SDK items (`message`, `reasoning`, `function_call`, `function_call_result`) with epoch-millisecond
//! timestamps. Ported from `Codeg`'s `CodeBuddyParser` (`src-tauri/src/parsers/codebuddy.rs`: store 28-54, listing
//! 484-520, the summary in `parse_summary` 95-186, the transcript in `parse_detail` 187-448).
//!
//! Not ported (follow-up work): sub-agent transcripts under `<session-id>/subagents/` (they are not listed, and their
//! usage is not attributed to the parent), background-task notifications and their lifecycle, image prompts (blob
//! store), the MCP envelope of deferred tools, the Read line-range hint, and workflow journals.

mod builder;
mod messages;
mod records;
mod tools;

use std::path::{Path, PathBuf};

use dirigent_types::AgentId;

use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::jsonl;
use crate::meta::{SessionKey, SessionMeta, SourceLocation};
use crate::scan::{file_stamp, has_extension, scan_files};
use crate::source::{HistorySource, LoadedSession, ScanEntry};

/// The agent id of `CodeBuddy`.
pub const AGENT_ID: &str = "codebuddy";

/// Reads `CodeBuddy`'s session files.
#[derive(Debug, Clone)]
pub struct CodeBuddySource {
    agent_id: AgentId,
    projects_dir: Option<PathBuf>,
}

impl CodeBuddySource {
    /// Reads `$CODEBUDDY_CONFIG_DIR/projects`, else `~/.codebuddy/projects`.
    #[must_use]
    pub fn new(env: &SourceEnv) -> Self {
        let projects_dir =
            env.dir_or_home("CODEBUDDY_CONFIG_DIR", ".codebuddy").map(|config| config.join("projects"));
        Self { agent_id: AgentId::new(AGENT_ID), projects_dir }
    }

    /// Reads the given `projects` directory.
    #[must_use]
    pub fn with_projects_dir(projects_dir: impl Into<PathBuf>) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), projects_dir: Some(projects_dir.into()) }
    }

    /// Whether `path` is `<projects>/<project>/<session>.jsonl`. Sub-agent files sit deeper and do not match.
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
        let finished = builder.finish();
        let native_id = location.path.file_stem().and_then(|stem| stem.to_str()).unwrap_or_default();
        let cwd = finished.cwd.or_else(|| {
            let dir = location.path.parent()?.file_name()?.to_str()?;
            Some(decode_project_dir(dir))
        });
        let updated_at_ms = finished.last_ms.unwrap_or(stamp.modified_ms);
        let meta = SessionMeta {
            key: SessionKey::new(self.agent_id.clone(), native_id),
            title: finished.title,
            cwd,
            git_branch: None,
            models: finished.models,
            created_at_ms: finished.first_ms.unwrap_or(updated_at_ms),
            updated_at_ms,
            message_count: finished.message_count,
            usage: finished.usage,
            parent: None,
            location: location.clone(),
            stamp,
        };
        Ok(LoadedSession { meta, transcript: finished.transcript, skipped_lines: stats.skipped })
    }
}

/// `CodeBuddy` names a project directory after the working directory with every `/` replaced by `-`. The encoding is
/// lossy; this is only the fallback for a file whose records never gave a `cwd`.
fn decode_project_dir(name: &str) -> String {
    name.replace('-', "/")
}

impl HistorySource for CodeBuddySource {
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

    fn read_meta(&self, entry: &ScanEntry) -> Result<Option<SessionMeta>, HistoryError> {
        let loaded = self.read(&entry.location, false)?;
        Ok((loaded.meta.message_count > 0).then_some(loaded.meta))
    }

    fn load(&self, location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        self.read(location, true)
    }
}
