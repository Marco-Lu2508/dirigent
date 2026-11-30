// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Kiro CLI: each session is an event log `sessions/cli/<id>.jsonl` under `$KIRO_HOME` (used verbatim) or
//! `~/.kiro`, with `<id>.json` metadata rewritten at the end of every turn. Ported from Codeg's `KiroParser`
//! (`src-tauri/src/parsers/kiro.rs`, lines 1-80 for the store and 145-225, 280-484, 485-617, 734-920 for the
//! records), reduced to what Dirigent's transcript model shows.
//!
//! The session's stamp combines both files: `len` is the sum and `modified_ms` the newer of the two, so a turn
//! that only rewrites the metadata still changes it. `locate` maps either file to the log.
//!
//! Not ported: token usage (the log holds only context percentages, so usage stays zero), the model fallbacks
//! to the thinking blocks and to the last turn (the metadata's model is the only source), `ResetTo` (a rewind is
//! a new session in Kiro) and the `<id>/` task directory and `.lock` and `.history` files, which are ignored.
//! Per-call purposes and read line offsets are dropped, see `tools.rs`.

mod builder;
mod metadata;
mod tools;

use std::path::{Path, PathBuf};

use dirigent_types::AgentId;

use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::jsonl;
use crate::meta::{SessionKey, SessionMeta, SourceLocation, SourceStamp, TokenUsage};
use crate::scan::{file_stamp, has_extension, scan_files};
use crate::source::{HistorySource, LoadedSession, ScanEntry};
use crate::text::title_from_text;

/// The agent id of Kiro (the catalog id).
pub const AGENT_ID: &str = "kiro";

/// Reads Kiro's session logs.
#[derive(Debug, Clone)]
pub struct KiroSource {
    agent_id: AgentId,
    sessions_dir: Option<PathBuf>,
}

impl KiroSource {
    /// Reads `$KIRO_HOME/sessions/cli`, else `~/.kiro/sessions/cli`.
    #[must_use]
    pub fn new(env: &SourceEnv) -> Self {
        let home =
            env.var("KIRO_HOME").map(PathBuf::from).or_else(|| env.home().map(|home| home.join(".kiro")));
        Self::with_sessions_dir_opt(home.map(|home| home.join("sessions").join("cli")))
    }

    /// Reads the given `sessions/cli` directory.
    #[must_use]
    pub fn with_sessions_dir(sessions_dir: impl Into<PathBuf>) -> Self {
        Self::with_sessions_dir_opt(Some(sessions_dir.into()))
    }

    fn with_sessions_dir_opt(sessions_dir: Option<PathBuf>) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), sessions_dir }
    }

    /// The directory holding the event logs and metadata files.
    #[must_use]
    pub fn sessions_dir(&self) -> Option<&Path> {
        self.sessions_dir.as_deref()
    }

    /// Whether `path` is a log directly inside the sessions directory.
    fn is_session_file(&self, path: &Path) -> bool {
        self.sessions_dir.as_deref().is_some_and(|dir| path.parent() == Some(dir))
            && has_extension(path, "jsonl")
    }

    /// The combined stamp of a log and its metadata file. A missing metadata file adds nothing.
    fn stamp(log: &Path) -> Result<SourceStamp, HistoryError> {
        let log_stamp = file_stamp(log)?;
        match file_stamp(&log.with_extension("json")) {
            Ok(meta) => Ok(SourceStamp {
                len: log_stamp.len.saturating_add(meta.len),
                modified_ms: log_stamp.modified_ms.max(meta.modified_ms),
            }),
            Err(_) => Ok(log_stamp),
        }
    }

    /// Reads one session. `collect` decides whether the transcript is built.
    fn read(&self, location: &SourceLocation, collect: bool) -> Result<LoadedSession, HistoryError> {
        if location.entry.is_some() || !self.is_session_file(&location.path) {
            return Err(HistoryError::NotFound(location.path.display().to_string()));
        }
        let stamp = Self::stamp(&location.path)?;
        let mut builder = builder::Builder::new(collect);
        let stats = jsonl::read_file(&location.path, |record| builder.feed(&record))?;
        let finished = builder.finish();
        let info = std::fs::read(location.path.with_extension("json"))
            .map_or_else(|_| metadata::Metadata::default(), |bytes| metadata::parse(&bytes));

        let native_id = location.path.file_stem().and_then(|stem| stem.to_str()).unwrap_or_default();
        let updated_at_ms = finished.last_ms.max(info.updated_ms).unwrap_or(stamp.modified_ms);
        let created_at_ms = finished.first_ms.or(info.created_ms).unwrap_or(updated_at_ms);
        let title = info.title.or_else(|| finished.first_prompt.as_deref().and_then(title_from_text));
        let mut meta = SessionMeta {
            key: SessionKey::new(self.agent_id.clone(), native_id),
            title,
            cwd: info.cwd,
            git_branch: None,
            models: Vec::new(),
            created_at_ms,
            updated_at_ms,
            message_count: finished.message_count,
            usage: TokenUsage::default(),
            parent: None,
            location: location.clone(),
            stamp,
        };
        if let Some(model) = &info.model {
            meta.push_model(model);
        }
        Ok(LoadedSession { meta, transcript: finished.transcript, skipped_lines: stats.skipped })
    }
}

impl HistorySource for KiroSource {
    fn agent_id(&self) -> &AgentId {
        &self.agent_id
    }

    fn watch_roots(&self) -> Vec<PathBuf> {
        self.sessions_dir.iter().cloned().collect()
    }

    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError> {
        let Some(dir) = &self.sessions_dir else { return Ok(Vec::new()) };
        // Depth 0: the task directories `<id>/` and the `.lock` and `.history` files are not sessions.
        scan_files(dir, 0, &|path| has_extension(path, "jsonl"))?
            .into_iter()
            .map(|entry| {
                let stamp = Self::stamp(&entry.location.path)?;
                Ok(ScanEntry { location: entry.location, stamp })
            })
            .collect()
    }

    /// A log or its metadata file maps to the log. Other changes (the lock file, the task directory) are not
    /// session data, so they request a rescan.
    fn locate(&self, changed: &Path) -> Option<SourceLocation> {
        let dir = self.sessions_dir.as_deref()?;
        if changed.parent()? != dir {
            return None;
        }
        match changed.extension()?.to_str()? {
            "jsonl" | "json" => Some(SourceLocation::file(changed.with_extension("jsonl"))),
            _ => None,
        }
    }

    fn read_meta(&self, entry: &ScanEntry) -> Result<Option<SessionMeta>, HistoryError> {
        let loaded = self.read(&entry.location, false)?;
        Ok((loaded.meta.message_count > 0).then_some(loaded.meta))
    }

    fn load(&self, location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        self.read(location, true)
    }
}
