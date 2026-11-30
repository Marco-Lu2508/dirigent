// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Kimi Code: one event log per session under `<home>/sessions/<bucket>/<session-id>/agents/main/wire.jsonl`, where
//! `<home>` is `$KIMI_CODE_HOME` or `~/.kimi-code`. Ported from Codeg's `KimiCodeParser` (`src-tauri/src/parsers/
//! kimi_code.rs`, lines 27-91 for the store, 126-194 for the summary, 352-608 for `parse_wire`, 705-751 for prompt
//! display, 934-1000 for tool previews, 1256-1296 for usage and 1344-1403 for title and model).
//!
//! The working directory comes from `<home>/session_index.jsonl` (`sessionId`, `workDir`), the title from the
//! session's `state.json` and the model from its `logs/kimi-code.log` (`model=` on an `llm config` line). A session
//! without an index line has no `cwd`; Kimi's bucket name is a one-way hash, so no path is guessed from it.
//!
//! Not ported (see `docs/plans/P1-history.md`): sub-agent streams under `agents/agent-<n>/` (ignored, so they are
//! not listed as sessions), fork inheritance (`inherited_lines`), `ExitPlanMode` review wording beyond the success
//! prefixes, skill and plugin slash-command prompts, image capture, context-window occupancy and edit diffs.

mod sidecar;
mod tools;
mod wire;

use std::path::{Path, PathBuf};

use dirigent_types::AgentId;

use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::jsonl;
use crate::meta::{SessionKey, SessionMeta, SourceLocation, SourceStamp, push_unique_model};
use crate::scan::{file_stamp, scan_files, system_time_ms};
use crate::source::{HistorySource, LoadedSession, ScanEntry};

/// The agent id of Kimi Code.
pub const AGENT_ID: &str = "kimi-code";

/// Reads Kimi Code's session logs.
#[derive(Debug, Clone)]
pub struct KimiCodeSource {
    agent_id: AgentId,
    home: Option<PathBuf>,
}

impl KimiCodeSource {
    /// Reads `$KIMI_CODE_HOME`, else `~/.kimi-code`.
    #[must_use]
    pub fn new(env: &SourceEnv) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), home: env.dir_or_home("KIMI_CODE_HOME", ".kimi-code") }
    }

    /// Reads the given Kimi Code home directory (the one holding `sessions/` and `session_index.jsonl`).
    #[must_use]
    pub fn with_home_dir(home: impl Into<PathBuf>) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), home: Some(home.into()) }
    }

    /// The home directory, if known.
    #[must_use]
    pub fn home_dir(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    fn sessions_dir(&self) -> Option<PathBuf> {
        self.home.as_ref().map(|home| home.join("sessions"))
    }

    fn index_file(&self) -> Option<PathBuf> {
        self.home.as_ref().map(|home| home.join("session_index.jsonl"))
    }

    /// Whether `path` is `<sessions>/<bucket>/<session-id>/agents/main/wire.jsonl`.
    fn is_session_file(&self, path: &Path) -> bool {
        let Some(sessions) = self.sessions_dir() else { return false };
        let Ok(relative) = path.strip_prefix(&sessions) else { return false };
        let parts: Vec<&std::ffi::OsStr> = relative.iter().collect();
        parts.len() == 5 && parts[2] == "agents" && parts[3] == "main" && parts[4] == "wire.jsonl"
    }

    /// Stamp of a session: the wire log's size and time, plus `state.json` when it exists.
    fn stamp_of(path: &Path, session_dir: &Path) -> Result<SourceStamp, HistoryError> {
        let wire = file_stamp(path)?;
        let state = std::fs::metadata(session_dir.join("state.json")).ok();
        Ok(match state {
            Some(metadata) => SourceStamp {
                len: wire.len.saturating_add(metadata.len()),
                modified_ms: wire.modified_ms.max(metadata.modified().map_or(0, system_time_ms)),
            },
            None => wire,
        })
    }

    /// Session id to working directory, from `session_index.jsonl`. A missing index is an empty map.
    fn workdirs(&self) -> std::collections::HashMap<String, String> {
        let mut map = std::collections::HashMap::new();
        let Some(index) = self.index_file() else { return map };
        if !index.is_file() {
            return map;
        }
        // A read error mid-file only loses the remaining index lines; it never fails a session read.
        let _ = jsonl::read_file(&index, |record| {
            let id = record.get("sessionId").and_then(serde_json::Value::as_str);
            let dir = record.get("workDir").and_then(serde_json::Value::as_str).map(str::trim);
            if let (Some(id), Some(dir)) = (id, dir.filter(|dir| !dir.is_empty())) {
                map.insert(id.to_owned(), dir.to_owned());
            }
        });
        map
    }

    /// Reads one session. `collect` decides whether the transcript is built.
    fn read(&self, location: &SourceLocation, collect: bool) -> Result<LoadedSession, HistoryError> {
        if location.entry.is_some() || !self.is_session_file(&location.path) {
            return Err(HistoryError::NotFound(location.path.display().to_string()));
        }
        let session_dir = session_dir_of(&location.path)
            .ok_or_else(|| HistoryError::NotFound(location.path.display().to_string()))?;
        let stamp = Self::stamp_of(&location.path, &session_dir)?;
        let mut builder = wire::Builder::new(collect);
        let stats = jsonl::read_file(&location.path, |record| builder.feed(&record))?;
        let finished = builder.finish();
        let native_id = session_dir.file_name().and_then(|name| name.to_str()).unwrap_or_default().to_owned();

        let updated_at_ms = finished.last_ms.unwrap_or(stamp.modified_ms);
        let mut models = Vec::new();
        if let Some(model) = sidecar::log_model(&session_dir).or(finished.model_alias) {
            push_unique_model(&mut models, &model);
        }
        let title = sidecar::state_title(&session_dir)
            .or_else(|| finished.first_prompt.as_deref().and_then(crate::text::title_from_text));
        let meta = SessionMeta {
            key: SessionKey::new(self.agent_id.clone(), native_id.clone()),
            title,
            cwd: self.workdirs().remove(&native_id),
            git_branch: None,
            models,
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

/// The session directory of a wire log: `<session>/agents/main/wire.jsonl` has three parents above the file.
fn session_dir_of(wire: &Path) -> Option<PathBuf> {
    wire.parent()?.parent()?.parent().map(Path::to_path_buf)
}

impl HistorySource for KimiCodeSource {
    fn agent_id(&self) -> &AgentId {
        &self.agent_id
    }

    fn watch_roots(&self) -> Vec<PathBuf> {
        self.sessions_dir().into_iter().chain(self.index_file()).collect()
    }

    /// Lists `<bucket>/<session>/agents/main/wire.jsonl` files, with stamps that include `state.json`.
    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError> {
        let Some(sessions) = self.sessions_dir() else { return Ok(Vec::new()) };
        let found = scan_files(&sessions, 4, &|path| self.is_session_file(path))?;
        found
            .into_iter()
            .map(|entry| {
                let session_dir = session_dir_of(&entry.location.path).unwrap_or_default();
                let stamp = Self::stamp_of(&entry.location.path, &session_dir)?;
                Ok(ScanEntry { location: entry.location, stamp })
            })
            .collect()
    }

    /// A change inside a session maps to that session's main wire log. Anything else (the index, a bucket)
    /// rescans the store.
    fn locate(&self, changed: &Path) -> Option<SourceLocation> {
        let sessions = self.sessions_dir()?;
        let relative = changed.strip_prefix(&sessions).ok()?;
        let mut parts = relative.iter();
        let bucket = parts.next()?;
        let session = parts.next()?;
        Some(SourceLocation::file(sessions.join(bucket).join(session).join("agents/main/wire.jsonl")))
    }

    fn read_meta(&self, entry: &ScanEntry) -> Result<Option<SessionMeta>, HistoryError> {
        let loaded = self.read(&entry.location, false)?;
        Ok((loaded.meta.message_count > 0).then_some(loaded.meta))
    }

    fn load(&self, location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        self.read(location, true)
    }
}
