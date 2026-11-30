// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! `DeepSeek` (`DeepSeek` Harness via `deepseek-acp`): one generation-addressed event log per session under
//! `<sessions root>/<munged cwd>/<session id>/session[.vN].jsonl[.zstd]`. The sessions root is
//! `$DEEPSEEK_ACP_SESSIONS_ROOT`, else `$DSH_HOME/sessions`, else `~/.dsh/sessions`. Ported from Codeg's
//! `DeepSeekParser` (`src-tauri/src/parsers/deepseek.rs`, lines 33-186 and 423-546), see [`log`] and [`fold`].
//!
//! Not ported (follow-up work): sub-agent sessions are read but report no messages (they are not listed); image
//! attachments render as `[image]` without the attachment store; the munged cwd directory is not decoded, so a
//! session without a recorded `cwd` has none.

mod fold;
mod log;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use dirigent_types::AgentId;

use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::meta::{SessionKey, SessionMeta, SourceLocation};
use crate::scan::{file_stamp, scan_files};
use crate::source::{HistorySource, LoadedSession, ScanEntry};

/// The agent id of `DeepSeek`.
pub const AGENT_ID: &str = "deepseek";

/// Reads `DeepSeek`'s session logs.
#[derive(Debug, Clone)]
pub struct DeepSeekSource {
    agent_id: AgentId,
    sessions_root: Option<PathBuf>,
}

impl DeepSeekSource {
    /// Reads the sessions root resolved from `env`.
    #[must_use]
    pub fn new(env: &SourceEnv) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), sessions_root: sessions_root(env) }
    }

    /// Reads the given sessions root (the directory holding one folder per working directory).
    #[must_use]
    pub fn with_sessions_root(root: impl Into<PathBuf>) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), sessions_root: Some(root.into()) }
    }

    /// The sessions root, if known.
    #[must_use]
    pub fn sessions_root(&self) -> Option<&Path> {
        self.sessions_root.as_deref()
    }

    /// Whether `path` is a log directly inside `<root>/<munged cwd>/<session id>/`.
    fn is_session_log(&self, path: &Path) -> bool {
        let Some(root) = self.sessions_root.as_deref() else { return false };
        let is_log =
            path.file_name().and_then(|name| name.to_str()).and_then(log::parse_generation_name).is_some();
        is_log && path.parent().and_then(Path::parent).and_then(Path::parent) == Some(root)
    }

    /// Reads one session log. `collect` decides whether the transcript is built.
    fn read(&self, location: &SourceLocation, collect: bool) -> Result<LoadedSession, HistoryError> {
        let path = &location.path;
        if location.entry.is_some() || !self.is_session_log(path) {
            return Err(HistoryError::NotFound(path.display().to_string()));
        }
        let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        let Some((_, encoding)) = log::parse_generation_name(name) else {
            return Err(HistoryError::NotFound(path.display().to_string()));
        };
        let stamp = file_stamp(path)?;
        let native_id = path
            .parent()
            .and_then(Path::file_name)
            .and_then(|dir| dir.to_str())
            .unwrap_or_default()
            .to_owned();
        let mut folder = fold::Folder::new(collect);
        let stats = log::for_each_record(path, encoding, |record| folder.feed(&record))?;
        let finished = folder.finish();
        let meta = SessionMeta {
            key: SessionKey::new(self.agent_id.clone(), native_id),
            title: finished.title,
            cwd: finished.cwd,
            git_branch: None,
            models: finished.models,
            created_at_ms: finished.first_ms.unwrap_or(stamp.modified_ms),
            updated_at_ms: finished.last_ms.unwrap_or(stamp.modified_ms),
            // Sub-agent sessions are not conversations the user started: they keep their transcript but no count.
            message_count: if finished.delegated { 0 } else { finished.message_count },
            usage: finished.usage,
            parent: None,
            location: location.clone(),
            stamp,
        };
        Ok(LoadedSession { meta, transcript: finished.transcript, skipped_lines: stats.skipped })
    }
}

/// `$DEEPSEEK_ACP_SESSIONS_ROOT`, else `$DSH_HOME/sessions`, else `~/.dsh/sessions`.
fn sessions_root(env: &SourceEnv) -> Option<PathBuf> {
    match env.var("DEEPSEEK_ACP_SESSIONS_ROOT") {
        Some(root) => Some(env.expand_tilde(root)),
        None => env.dir_or_home("DSH_HOME", ".dsh").map(|home| home.join("sessions")),
    }
}

impl HistorySource for DeepSeekSource {
    fn agent_id(&self) -> &AgentId {
        &self.agent_id
    }

    fn watch_roots(&self) -> Vec<PathBuf> {
        self.sessions_root.iter().cloned().collect()
    }

    /// Lists the live log of every session: the highest generation of the winning encoding in each session
    /// directory. Older generations are not sessions.
    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError> {
        let Some(root) = &self.sessions_root else { return Ok(Vec::new()) };
        let logs = scan_files(root, 2, &|path| self.is_session_log(path))?;
        let mut by_dir: BTreeMap<PathBuf, Vec<ScanEntry>> = BTreeMap::new();
        for entry in logs {
            if let Some(dir) = entry.location.path.parent() {
                by_dir.entry(dir.to_path_buf()).or_default().push(entry);
            }
        }
        let mut live = Vec::new();
        for entries in by_dir.into_values() {
            let listing = entries.iter().filter_map(|entry| {
                let name = entry.location.path.file_name()?.to_os_string();
                Some(Ok::<_, std::io::Error>((name, entry.location.path.clone())))
            });
            let Some((chosen, _)) = log::select_log(listing) else { continue };
            live.extend(entries.into_iter().find(|entry| entry.location.path == chosen));
        }
        live.sort_by(|a, b| a.location.cmp(&b.location));
        Ok(live)
    }

    fn read_meta(&self, entry: &ScanEntry) -> Result<Option<SessionMeta>, HistoryError> {
        let loaded = self.read(&entry.location, false)?;
        Ok((loaded.meta.message_count > 0).then_some(loaded.meta))
    }

    fn load(&self, location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        self.read(location, true)
    }
}
