// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Gemini CLI: chat files under `<base>/tmp/<project>/chats/` and `<base>/history/<project>/chats/`, where `<base>` is
//! `$GEMINI_CLI_HOME/.gemini` or `~/.gemini`. A main session is `chats/session-*.json(l)`; a sub-agent transcript is
//! `chats/<parent-id>/<id>.json(l)` and is a child of its parent. Ported from Codeg's `GeminiParser`
//! (`src-tauri/src/parsers/gemini.rs`, lines 98-119, 248-493 and 646-1119).
//!
//! Not ported: the `$set.directories` workspace list beyond the first entry, token totals beyond the four buckets,
//! and Codeg's conversation-level folder names (Dirigent derives the project from `cwd`).

mod fold;
mod project;
mod store;
mod tools;
pub(crate) mod turns;

use std::path::{Path, PathBuf};

use dirigent_types::AgentId;

use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::meta::{SessionKey, SessionMeta, SourceLocation};
use crate::scan::{file_stamp, scan_files};
use crate::source::{HistorySource, LoadedSession, ScanEntry};
use crate::timestamp::value_ms;

/// The agent id of Gemini CLI.
pub const AGENT_ID: &str = "gemini-cli";

/// Reads Gemini CLI's chat files.
#[derive(Debug, Clone)]
pub struct GeminiCliSource {
    agent_id: AgentId,
    base: Option<PathBuf>,
}

impl GeminiCliSource {
    /// Reads `$GEMINI_CLI_HOME/.gemini`, else `~/.gemini`.
    #[must_use]
    pub fn new(env: &SourceEnv) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), base: project::base_dir(env) }
    }

    /// Reads the given `.gemini` directory.
    #[must_use]
    pub fn with_base_dir(base: impl Into<PathBuf>) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), base: Some(base.into()) }
    }

    /// The `.gemini` directory this source reads.
    #[must_use]
    pub fn base_dir(&self) -> Option<&Path> {
        self.base.as_deref()
    }

    /// The `tmp` and `history` directories that hold chat files.
    fn roots(&self) -> Vec<PathBuf> {
        self.base.iter().flat_map(|base| [base.join("tmp"), base.join("history")]).collect()
    }

    /// Whether `path` is a chat file below one of the chat roots.
    fn is_chat(&self, path: &Path) -> bool {
        self.roots().iter().any(|root| path.starts_with(root)) && store::is_chat_file(path)
    }

    /// Reads one chat. `collect` decides whether the transcript is built.
    fn read(&self, location: &SourceLocation, collect: bool) -> Result<LoadedSession, HistoryError> {
        if location.entry.is_some() || !self.is_chat(&location.path) {
            return Err(HistoryError::NotFound(location.path.display().to_string()));
        }
        let stamp = file_stamp(&location.path)?;
        let chat = store::read(&location.path)?;
        let folded = fold::fold(&chat.metadata, &chat.messages, collect);
        let native_id = match chat.metadata.get("sessionId").and_then(|v| v.as_str()) {
            Some(id) if !id.is_empty() => id.to_owned(),
            _ => location.path.file_stem().and_then(|stem| stem.to_str()).unwrap_or_default().to_owned(),
        };
        let parent = self.parent_of(&location.path, &chat.metadata);
        let cwd = folded.directory.clone().or_else(|| {
            let alias = project::alias_of(&location.path)?;
            self.base.as_deref().and_then(|base| project::root_of(base, &alias))
        });
        let updated_at_ms = chat
            .metadata
            .get("lastUpdated")
            .and_then(value_ms)
            .or(folded.last_ms)
            .unwrap_or(stamp.modified_ms);
        let created_at_ms =
            chat.metadata.get("startTime").and_then(value_ms).or(folded.first_ms).unwrap_or(updated_at_ms);
        let meta = SessionMeta {
            key: SessionKey::new(self.agent_id.clone(), native_id),
            title: folded.title,
            cwd,
            git_branch: None,
            models: folded.models,
            created_at_ms,
            updated_at_ms,
            message_count: folded.message_count,
            usage: folded.usage,
            parent,
            location: location.clone(),
            stamp,
        };
        Ok(LoadedSession { meta, transcript: folded.transcript, skipped_lines: chat.skipped })
    }

    /// The parent of a sub-agent transcript: the directory above its file when that directory's parent is `chats`
    /// and the metadata says `kind: "subagent"`.
    fn parent_of(
        &self,
        path: &Path,
        metadata: &serde_json::Map<String, serde_json::Value>,
    ) -> Option<SessionKey> {
        if metadata.get("kind").and_then(|v| v.as_str()) != Some("subagent") {
            return None;
        }
        let dir = path.parent()?;
        let parent_id = dir.file_name()?.to_str()?;
        if dir.parent()?.file_name()?.to_str()? != "chats" {
            return None;
        }
        Some(SessionKey::new(self.agent_id.clone(), parent_id))
    }
}

impl HistorySource for GeminiCliSource {
    fn agent_id(&self) -> &AgentId {
        &self.agent_id
    }

    fn watch_roots(&self) -> Vec<PathBuf> {
        self.roots()
    }

    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError> {
        let mut found = Vec::new();
        for root in self.roots() {
            // tmp/<project>/chats/<parent>/<id>.jsonl is three levels below the root.
            found.extend(scan_files(&root, 4, &|path| store::is_chat_file(path))?);
        }
        found.sort_by(|a, b| a.location.path.cmp(&b.location.path));
        found.dedup_by(|a, b| a.location.path == b.location.path);
        Ok(found)
    }

    fn locate(&self, changed: &Path) -> Option<SourceLocation> {
        self.is_chat(changed).then(|| SourceLocation::file(changed))
    }

    fn read_meta(&self, entry: &ScanEntry) -> Result<Option<SessionMeta>, HistoryError> {
        let loaded = self.read(&entry.location, false)?;
        Ok((loaded.meta.message_count > 0).then_some(loaded.meta))
    }

    fn load(&self, location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        self.read(location, true)
    }
}
