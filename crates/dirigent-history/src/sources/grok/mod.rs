// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Grok Build: one directory per session under `<grok home>/sessions/<percent-encoded-cwd>/<session-id>/`, where the
//! home is `$GROK_HOME` or `~/.grok`. The session holds `updates.jsonl` (the ACP `session/update` stream, read here)
//! and `summary.json` (metadata). Ported from Codeg's `GrokParser` (`src-tauri/src/parsers/grok.rs`, lines 68-103,
//! 170-226 and 592-653; the folding is in `builder.rs`).
//!
//! Not ported (follow-up work, see `docs/plans/P1-history.md`): the background-command and subagent envelopes, the
//! `ask_user_question` answers recovered from `chat_history.jsonl`, plan files, and the context-window and token
//! figures (Grok's ACP stream carries no usage here, so `usage` stays zero). Sub-agent sessions are listed with
//! their `parent`; Codeg hides them from the sidebar instead, which is a UI decision.

mod builder;
mod summary;
mod tools;

use std::path::{Path, PathBuf};

use dirigent_types::AgentId;

use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::jsonl;
use crate::meta::{SessionKey, SessionMeta, SourceLocation, SourceStamp, TokenUsage, push_unique_model};
use crate::scan::{file_stamp, scan_files};
use crate::source::{HistorySource, LoadedSession, ScanEntry};

/// The agent id of Grok.
pub const AGENT_ID: &str = "grok";

/// The transcript file of a session directory.
const UPDATES: &str = "updates.jsonl";
/// The metadata file of a session directory.
const SUMMARY: &str = "summary.json";

/// Reads Grok's session directories.
#[derive(Debug, Clone)]
pub struct GrokSource {
    agent_id: AgentId,
    sessions_dir: Option<PathBuf>,
}

impl GrokSource {
    /// Reads `$GROK_HOME/sessions`, else `~/.grok/sessions`.
    #[must_use]
    pub fn new(env: &SourceEnv) -> Self {
        let sessions_dir = env.dir_or_home("GROK_HOME", ".grok").map(|home| home.join("sessions"));
        Self { agent_id: AgentId::new(AGENT_ID), sessions_dir }
    }

    /// Reads the given `sessions` directory.
    #[must_use]
    pub fn with_sessions_dir(sessions_dir: impl Into<PathBuf>) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), sessions_dir: Some(sessions_dir.into()) }
    }

    /// The directory holding one group directory per working directory.
    #[must_use]
    pub fn sessions_dir(&self) -> Option<&Path> {
        self.sessions_dir.as_deref()
    }

    /// Whether `path` is `<sessions>/<group>/<session>/updates.jsonl`.
    fn is_session_file(&self, path: &Path) -> bool {
        let Some(sessions) = self.sessions_dir.as_deref() else { return false };
        path.file_name().and_then(|name| name.to_str()) == Some(UPDATES)
            && path.parent().and_then(Path::parent).and_then(Path::parent) == Some(sessions)
    }

    /// Reads one session. `collect` decides whether the transcript is built.
    fn read(&self, location: &SourceLocation, collect: bool) -> Result<LoadedSession, HistoryError> {
        if location.entry.is_some() || !self.is_session_file(&location.path) {
            return Err(HistoryError::NotFound(location.path.display().to_string()));
        }
        let Some(session_dir) = location.path.parent() else {
            return Err(HistoryError::NotFound(location.path.display().to_string()));
        };
        let stamp = stamp_of(session_dir)?;
        let summary = summary::read(session_dir);
        let mut builder = builder::Builder::new(collect);
        let mut index = 0_u32;
        let stats = jsonl::read_file(&location.path, |record| {
            builder.feed(index, &record);
            index = index.saturating_add(1);
        })?;
        let finished = builder.finish();

        let native_id = session_dir.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        let updated_at_ms = finished.last_ms.or(summary.updated_ms).unwrap_or(stamp.modified_ms);
        let mut models = finished.models;
        if let Some(model) = summary.model.as_deref() {
            push_unique_model(&mut models, model);
        }
        let meta = SessionMeta {
            key: SessionKey::new(self.agent_id.clone(), native_id),
            title: summary.title.or(finished.title),
            cwd: summary
                .cwd
                .or_else(|| session_dir.parent().and_then(Path::file_name)?.to_str().map(group_cwd)),
            git_branch: summary.git_branch,
            models,
            created_at_ms: summary.created_ms.or(finished.first_ms).unwrap_or(updated_at_ms),
            updated_at_ms,
            message_count: finished.message_count,
            usage: TokenUsage::default(),
            parent: summary.parent_id.map(|parent| SessionKey::new(self.agent_id.clone(), parent)),
            location: location.clone(),
            stamp,
        };
        Ok(LoadedSession { meta, transcript: finished.transcript, skipped_lines: stats.skipped })
    }
}

/// The stamp of a session: `updates.jsonl` and `summary.json` together, so a change to either refreshes it.
fn stamp_of(session_dir: &Path) -> Result<SourceStamp, HistoryError> {
    let updates = file_stamp(&session_dir.join(UPDATES))?;
    let summary = file_stamp(&session_dir.join(SUMMARY)).unwrap_or_default();
    Ok(SourceStamp {
        len: updates.len.saturating_add(summary.len),
        modified_ms: updates.modified_ms.max(summary.modified_ms),
    })
}

/// Decodes a percent-encoded group directory name (the working directory) as a fallback when `summary.json`
/// lacks `info.cwd`. Long paths may be stored as a slug plus hash; those come back unchanged.
fn group_cwd(group: &str) -> String {
    let bytes = group.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let escaped = (byte == b'%')
            .then(|| bytes.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        if let Some(value) = escaped {
            out.push(value);
            at += 3;
        } else {
            out.push(byte);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl HistorySource for GrokSource {
    fn agent_id(&self) -> &AgentId {
        &self.agent_id
    }

    fn watch_roots(&self) -> Vec<PathBuf> {
        self.sessions_dir.iter().cloned().collect()
    }

    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError> {
        let Some(sessions) = &self.sessions_dir else { return Ok(Vec::new()) };
        let mut entries = scan_files(sessions, 2, &|path| self.is_session_file(path))?;
        for entry in &mut entries {
            if let Some(session_dir) = entry.location.path.parent()
                && let Ok(stamp) = stamp_of(session_dir)
            {
                entry.stamp = stamp;
            }
        }
        Ok(entries)
    }

    /// A change to `updates.jsonl` or `summary.json` of a session maps to that session's transcript file.
    fn locate(&self, changed: &Path) -> Option<SourceLocation> {
        let sessions = self.sessions_dir.as_deref()?;
        let mut parts = changed.strip_prefix(sessions).ok()?.components();
        let group = parts.next()?.as_os_str();
        let session = parts.next()?.as_os_str();
        let file = parts.next()?.as_os_str();
        if parts.next().is_some() || (file != UPDATES && file != SUMMARY) {
            return None;
        }
        let location = SourceLocation::file(sessions.join(group).join(session).join(UPDATES));
        self.is_session_file(&location.path).then_some(location)
    }

    fn read_meta(&self, entry: &ScanEntry) -> Result<Option<SessionMeta>, HistoryError> {
        let loaded = self.read(&entry.location, false)?;
        Ok((loaded.meta.message_count > 0).then_some(loaded.meta))
    }

    fn load(&self, location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        self.read(location, true)
    }
}
