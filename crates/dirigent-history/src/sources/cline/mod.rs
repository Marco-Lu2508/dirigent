// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Cline's own session store. Version 3 keeps one directory per session under `<data>/sessions/<id>/`: the manifest
//! `<id>.json` and the conversation `<id>.messages.json`; the data directory is `CLINE_DATA_DIR`, else
//! `CLINE_DIR/data`, else `~/.cline/data`. The pre-3.x layout (`tasks/<id>/api_conversation_history.json` with the
//! titles in `state/taskHistory.json`) is read as well. Ported from Codeg's `ClineParser` (`src-tauri/src/parsers/
//! cline.rs`, lines 296-461, 515-672 and 797-1000), reduced to what Dirigent's transcript model shows.
//!
//! Not ported: the `<id>.compaction.json` sidecar (a compaction is read from its message marker instead), the
//! `terminal_marker_source` rule for stale sessions (the transcript's write time is the end), `sessions.db`, and the
//! legacy `ui_messages.json` request spend. Messages of agent-team teammates (`<other>.messages.json`) are never read
//! as sessions.

mod fold;
mod records;
mod store;

use std::path::{Path, PathBuf};

use dirigent_types::AgentId;
use serde_json::Value;

use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::meta::{SessionKey, SessionMeta, SourceLocation, SourceStamp};
use crate::scan::file_stamp;
use crate::source::{HistorySource, LoadedSession, ScanEntry};
use crate::text::title_from_text;
use crate::timestamp::{parse_rfc3339_ms, value_ms};

/// The agent id of Cline.
pub const AGENT_ID: &str = "cline";

/// Reads Cline's session files.
#[derive(Debug, Clone)]
pub struct ClineSource {
    agent_id: AgentId,
    data_dir: Option<PathBuf>,
}

/// What the store's own metadata says about a session; the conversation fills in the rest.
#[derive(Debug, Default)]
struct Header {
    title: Option<String>,
    prompt: Option<String>,
    cwd: Option<String>,
    git_branch: Option<String>,
    model: Option<String>,
    started_ms: Option<i64>,
}

impl ClineSource {
    /// Reads the data directory Cline uses for the environment `env`.
    #[must_use]
    pub fn new(env: &SourceEnv) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), data_dir: store::data_dir_for(env) }
    }

    /// Reads the given data directory (the one holding `sessions/` and `tasks/`).
    #[must_use]
    pub fn with_data_dir(data_dir: impl Into<PathBuf>) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), data_dir: Some(data_dir.into()) }
    }

    /// The data directory, if one is known.
    #[must_use]
    pub fn data_dir(&self) -> Option<&Path> {
        self.data_dir.as_deref()
    }

    /// Reads one session. `collect` decides whether the transcript is built.
    fn read(&self, location: &SourceLocation, collect: bool) -> Result<LoadedSession, HistoryError> {
        let not_found = || HistoryError::NotFound(location.path.display().to_string());
        let data = self.data_dir.as_deref().ok_or_else(not_found)?;
        if location.entry.is_some() {
            return Err(not_found());
        }
        if store::is_manifest(data, &location.path) {
            self.read_manifest_session(&location.path, collect)
        } else if store::is_legacy(data, &location.path) {
            self.read_legacy_task(data, &location.path, collect)
        } else {
            Err(not_found())
        }
    }

    /// A version 3 session: the manifest's metadata and the messages file.
    fn read_manifest_session(
        &self,
        manifest_path: &Path,
        collect: bool,
    ) -> Result<LoadedSession, HistoryError> {
        let bytes = store::read_bytes(manifest_path)?
            .ok_or_else(|| HistoryError::NotFound(manifest_path.display().to_string()))?;
        let manifest = parse_manifest(&bytes, manifest_path)?;
        let mut skipped = 0;
        let messages_file = messages_file(manifest_path, &manifest);
        let messages = store::read_messages(&messages_file, false, &mut skipped)?;
        let stamp = store::with_messages(manifest_path, file_stamp(manifest_path)?);
        let header = Header {
            title: records::str_field_at(&manifest, "/metadata/title"),
            prompt: records::str_field_at(&manifest, "/prompt")
                .and_then(|prompt| records::user_prompt(&prompt, true)),
            cwd: records::str_field_at(&manifest, "/cwd")
                .or_else(|| records::str_field_at(&manifest, "/workspace_root")),
            git_branch: records::str_field_at(&manifest, "/metadata/git/branch"),
            model: records::str_field_at(&manifest, "/model"),
            started_ms: records::str_field_at(&manifest, "/started_at").and_then(|at| parse_rfc3339_ms(&at)),
        };
        let location = SourceLocation::file(manifest_path);
        Ok(self.finish(&location, header, &messages, collect, stamp, skipped))
    }

    /// A pre-3.x task: the conversation file, with the title and cwd of its `taskHistory.json` entry.
    fn read_legacy_task(
        &self,
        data: &Path,
        path: &Path,
        collect: bool,
    ) -> Result<LoadedSession, HistoryError> {
        let stamp = file_stamp(path)?;
        let mut skipped = 0;
        let messages = store::read_messages(path, true, &mut skipped)?;
        let entry = store::legacy_entry(data, &store::native_id(path));
        let field = |key: &str| {
            entry
                .as_ref()
                .and_then(|value| value.get(key))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        let header = Header {
            title: None,
            prompt: field("task").and_then(|task| records::user_prompt(&task, true)),
            cwd: field("cwdOnTaskInitialization"),
            git_branch: None,
            model: field("modelId"),
            started_ms: entry.as_ref().and_then(|value| value.get("ts")).and_then(value_ms),
        };
        let location = SourceLocation::file(path);
        Ok(self.finish(&location, header, &messages, collect, stamp, skipped))
    }

    /// Folds the conversation and assembles the summary; the title is the metadata's, else the first prompt.
    fn finish(
        &self,
        location: &SourceLocation,
        header: Header,
        messages: &[(usize, records::Msg)],
        collect: bool,
        stamp: SourceStamp,
        skipped: u32,
    ) -> LoadedSession {
        let folded = fold::fold(messages, collect);
        let title = header
            .title
            .or(header.prompt)
            .or_else(|| folded.first_prompt.clone())
            .and_then(|text| title_from_text(&text));
        let models =
            if folded.models.is_empty() { header.model.into_iter().collect() } else { folded.models };
        let updated_at_ms = folded.last_ms.unwrap_or(stamp.modified_ms);
        let meta = SessionMeta {
            key: SessionKey::new(self.agent_id.clone(), store::native_id(&location.path)),
            title,
            cwd: header.cwd,
            git_branch: header.git_branch,
            models,
            created_at_ms: folded.first_ms.or(header.started_ms).unwrap_or(updated_at_ms),
            updated_at_ms,
            message_count: folded.message_count,
            usage: folded.usage,
            parent: None,
            location: location.clone(),
            stamp,
        };
        LoadedSession { meta, transcript: folded.transcript, skipped_lines: skipped }
    }
}

/// The manifest must be a JSON object; anything else is not a session this source can read.
fn parse_manifest(bytes: &[u8], path: &Path) -> Result<Value, HistoryError> {
    match serde_json::from_slice::<Value>(bytes) {
        Ok(value @ Value::Object(_)) => Ok(value),
        _ => Err(HistoryError::Unsupported {
            path: path.to_path_buf(),
            message: "session manifest is not a JSON object".to_owned(),
        }),
    }
}

/// The conversation file: the conventional name wins, the manifest's recorded path is the fallback.
fn messages_file(manifest_path: &Path, manifest: &Value) -> PathBuf {
    let conventional = store::messages_path(manifest_path);
    if conventional.exists() {
        return conventional;
    }
    records::str_field_at(manifest, "/messages_path")
        .map(PathBuf::from)
        .filter(|path| path.exists())
        .unwrap_or(conventional)
}

impl HistorySource for ClineSource {
    fn agent_id(&self) -> &AgentId {
        &self.agent_id
    }

    fn watch_roots(&self) -> Vec<PathBuf> {
        self.data_dir.iter().cloned().collect()
    }

    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError> {
        match &self.data_dir {
            Some(data) => store::scan(data),
            None => Ok(Vec::new()),
        }
    }

    fn locate(&self, changed: &Path) -> Option<SourceLocation> {
        store::locate(self.data_dir.as_deref()?, changed)
    }

    fn read_meta(&self, entry: &ScanEntry) -> Result<Option<SessionMeta>, HistoryError> {
        let loaded = self.read(&entry.location, false)?;
        Ok((loaded.meta.message_count > 0).then_some(loaded.meta))
    }

    fn load(&self, location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        self.read(location, true)
    }
}
