// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Codex: rollout files `sessions/YYYY/MM/DD/rollout-<ts>-<thread>.jsonl` under `$CODEX_HOME` (default
//! `~/.codex`). Ported from Codeg's `CodexParser` (`src-tauri/src/parsers/codex.rs`): the summary from
//! `parse_jsonl_summary` (666-1106), the transcript from the `event_msg` and `response_item` arms of
//! `parse_conversation_detail` (3511-6012), usage from `token_count` (6013-6120). Codeg source line ranges are
//! cited where the ports live; see `files.rs`, `fold.rs`, `calls.rs` and `items.rs`.
//!
//! Not ported (left out on purpose, see `docs/plans/P1-history-parsers.md`): forks and their inline replays,
//! sub-agent seeds, goals (`thread_goal_updated`), code mode, file citations, desktop attachments, async questions,
//! reasoning `response_item`s (the `agent_reasoning` events carry the same text), and `compacted` details beyond
//! the notice.
//!
//! Choices: a reverted thread writes a second rollout (`<ts>-<thread>_<n>.jsonl`); only the newest rollout per thread
//! is listed, and a change to a reverted file is a rescan. The session's name comes from `session_index.jsonl`
//! first, then the first prompt. Messages come from `event_msg` when the file has any `user_message` event;
//! otherwise from `response_item.message` (older CLIs).

mod calls;
mod files;
mod fold;
mod items;
pub(crate) mod turns;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use dirigent_types::AgentId;
use serde_json::Value;

use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::jsonl;
use crate::meta::{SessionKey, SessionMeta, SourceLocation};
use crate::scan::{file_stamp, scan_files};
use crate::source::{HistorySource, LoadedSession, ScanEntry};
use files::{RolloutName, parse_rollout_name, read_index};
use fold::Folder;

/// The agent id of Codex.
pub const AGENT_ID: &str = "codex";

/// Reads Codex's rollout files.
#[derive(Debug, Clone)]
pub struct CodexSource {
    agent_id: AgentId,
    home: Option<PathBuf>,
}

impl CodexSource {
    /// Reads `$CODEX_HOME`, else `~/.codex`.
    #[must_use]
    pub fn new(env: &SourceEnv) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), home: env.dir_or_home("CODEX_HOME", ".codex") }
    }

    /// Reads the given Codex home directory (the one that holds `sessions/`).
    #[must_use]
    pub fn with_home(home: impl Into<PathBuf>) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), home: Some(home.into()) }
    }

    fn sessions_dir(&self) -> Option<PathBuf> {
        self.home.as_ref().map(|home| home.join("sessions"))
    }

    fn index_path(&self) -> Option<PathBuf> {
        self.home.as_ref().map(|home| home.join("session_index.jsonl"))
    }

    /// The rollout name of `path` when it is `sessions/YYYY/MM/DD/<file>`, else `None`.
    fn rollout_name(&self, path: &Path) -> Option<RolloutName> {
        let relative = path.strip_prefix(self.sessions_dir()?).ok()?;
        if relative.components().count() != 4 {
            return None;
        }
        parse_rollout_name(path)
    }

    /// Reads one rollout. `collect` decides whether the transcript is built.
    fn read(&self, location: &SourceLocation, collect: bool) -> Result<LoadedSession, HistoryError> {
        let not_found = || HistoryError::NotFound(location.path.display().to_string());
        if location.entry.is_some() {
            return Err(not_found());
        }
        let name = self.rollout_name(&location.path).ok_or_else(not_found)?;
        let stamp = file_stamp(&location.path)?;
        let event_messages = has_event_messages(&location.path)?;
        let mut folder = Folder::new(collect, event_messages);
        let stats = jsonl::read_file(&location.path, |record| folder.feed(&record))?;
        let finished = folder.finish();
        let thread = finished.thread.clone().unwrap_or(name.thread);
        let title = self
            .index_path()
            .map(|path| read_index(&path))
            .and_then(|mut names| names.remove(&thread))
            .or(finished.prompt_title);
        let updated_at_ms = finished.last_ms.unwrap_or(stamp.modified_ms);
        let meta = SessionMeta {
            key: SessionKey::new(self.agent_id.clone(), thread),
            title,
            cwd: finished.cwd,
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
        Ok(LoadedSession { meta, transcript: finished.transcript, skipped_lines: stats.skipped })
    }
}

/// Whether the rollout has an `event_msg.user_message`. Decides where user and agent text come from, so it is
/// read before the fold; that costs one extra pass over the file.
fn has_event_messages(path: &Path) -> Result<bool, HistoryError> {
    let mut found = false;
    jsonl::read_file(path, |record| {
        let is_message = record.get("type").and_then(Value::as_str) == Some("event_msg")
            && record.pointer("/payload/type").and_then(Value::as_str) == Some("user_message");
        found |= is_message;
    })?;
    Ok(found)
}

impl HistorySource for CodexSource {
    fn agent_id(&self) -> &AgentId {
        &self.agent_id
    }

    fn watch_roots(&self) -> Vec<PathBuf> {
        self.sessions_dir().into_iter().chain(self.index_path()).collect()
    }

    /// Lists the newest rollout of every thread, sorted by path.
    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError> {
        let Some(sessions) = self.sessions_dir() else { return Ok(Vec::new()) };
        let files = scan_files(&sessions, 3, &|path| self.rollout_name(path).is_some())?;
        // Keyed by thread: a revert writes a newer rollout for the same thread, which replaces the older one.
        let mut newest: BTreeMap<String, (String, ScanEntry)> = BTreeMap::new();
        for entry in files {
            let Some(name) = self.rollout_name(&entry.location.path) else { continue };
            let candidate = (name.timestamp, entry);
            let replace = newest.get(&name.thread).is_none_or(|(timestamp, held)| {
                (timestamp.as_str(), &held.location.path) < (candidate.0.as_str(), &candidate.1.location.path)
            });
            if replace {
                newest.insert(name.thread, candidate);
            }
        }
        let mut entries: Vec<ScanEntry> = newest.into_values().map(|(_, entry)| entry).collect();
        entries.sort_by(|a, b| a.location.cmp(&b.location));
        Ok(entries)
    }

    /// A rollout maps to itself. A reverted rollout (its name has a `_`) maps to a rescan, because it can supersede
    /// the older file of its thread.
    fn locate(&self, changed: &Path) -> Option<SourceLocation> {
        self.rollout_name(changed)?;
        let file_name = changed.file_name()?.to_str()?;
        (!file_name.contains('_')).then(|| SourceLocation::file(changed))
    }

    fn read_meta(&self, entry: &ScanEntry) -> Result<Option<SessionMeta>, HistoryError> {
        let loaded = self.read(&entry.location, false)?;
        Ok((loaded.meta.message_count > 0).then_some(loaded.meta))
    }

    fn load(&self, location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        self.read(location, true)
    }
}
