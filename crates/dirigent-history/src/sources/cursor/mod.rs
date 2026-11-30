// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Cursor: each conversation is one SQLite store, `chats/<md5 of cwd>/<chat id>/store.db` (CLI and IDE chats) or
//! `acp-sessions/<id>/store.db` (ACP sessions, with a `meta.json` sidecar giving the cwd and title), under
//! `$CURSOR_CONFIG_DIR`, else `$XDG_CONFIG_HOME/cursor`, else `~/.cursor`. Ported from Codeg's `CursorParser`
//! (`src-tauri/src/parsers/cursor.rs`, lines 27-95 for the store and 141-300 for the summary and detail), reduced to
//! what Dirigent's model shows.
//!
//! One store is one session: its location is the `store.db` file and its stamp is the database stamp (the file and
//! its `-wal`). `locate` maps a changed `store.db` or its `meta.json` to that file.
//!
//! Not ported: the turn-timing journal and the read-write fallback for a store that cannot be opened read-only (both
//! explained in `turns.rs`), token usage, and the sub-agent children's parent links (sub-agent chats are not listed).
//! Missing or malformed blobs are counted in `skipped_lines`.

mod state;
mod store;
mod tools;
mod turns;

use std::path::{Path, PathBuf};

use dirigent_types::AgentId;
use serde_json::Value;

use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::meta::{SessionKey, SessionMeta, SourceLocation, SourceStamp, TokenUsage};
use crate::scan::scan_files;
use crate::source::{HistorySource, LoadedSession, ScanEntry};
use crate::sqlite::database_stamp;
use crate::text::title_from_text;

/// The agent id of Cursor (the catalog id).
pub const AGENT_ID: &str = "cursor";

/// Reads Cursor's conversation stores.
#[derive(Debug, Clone)]
pub struct CursorSource {
    agent_id: AgentId,
    config_dir: Option<PathBuf>,
}

impl CursorSource {
    /// Reads `$CURSOR_CONFIG_DIR`, else `$XDG_CONFIG_HOME/cursor`, else `~/.cursor`.
    #[must_use]
    pub fn new(env: &SourceEnv) -> Self {
        let dir = match env.var("CURSOR_CONFIG_DIR") {
            Some(dir) => Some(env.expand_tilde(dir)),
            None => match env.var("XDG_CONFIG_HOME") {
                Some(xdg) => Some(PathBuf::from(xdg).join("cursor")),
                None => env.home().map(|home| home.join(".cursor")),
            },
        };
        Self { agent_id: AgentId::new(AGENT_ID), config_dir: dir }
    }

    /// Reads the given Cursor config directory (the one holding `chats/` and `acp-sessions/`).
    #[must_use]
    pub fn with_config_dir(config_dir: impl Into<PathBuf>) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), config_dir: Some(config_dir.into()) }
    }

    fn chats_dir(&self) -> Option<PathBuf> {
        self.config_dir.as_ref().map(|dir| dir.join("chats"))
    }

    fn acp_dir(&self) -> Option<PathBuf> {
        self.config_dir.as_ref().map(|dir| dir.join("acp-sessions"))
    }

    /// Reads one store. `None` when the location holds no conversation: a missing or unreadable store, no chat
    /// metadata, a sub-agent's chat, or a chat without any turn.
    fn read(&self, location: &SourceLocation, stamp: SourceStamp, collect: bool) -> Option<LoadedSession> {
        let path = location.path();
        let store = store::Store::open(path)?;
        let chat = store.chat_meta()?;
        if chat.is_subagent {
            return None;
        }
        let state =
            chat.root_blob.as_deref().and_then(|id| store.blob(id)).map(|bytes| state::decode(&bytes));
        let state = state.unwrap_or_default();
        let folded = turns::fold(&store, &state, collect);
        let sidecar = read_sidecar(path.parent()?);
        let title =
            chat.name.or(sidecar.title).or_else(|| folded.first_prompt.as_deref().and_then(title_from_text));
        let created_at_ms = chat.created_ms.or(state.started_ms).unwrap_or(stamp.modified_ms);
        let mut meta = SessionMeta {
            key: SessionKey::new(self.agent_id.clone(), native_id(path)),
            title,
            cwd: sidecar.cwd.or_else(|| state.workspace_path()),
            git_branch: state.git_branch.clone(),
            models: Vec::new(),
            created_at_ms,
            updated_at_ms: stamp.modified_ms.max(created_at_ms),
            message_count: folded.message_count,
            usage: TokenUsage::default(),
            parent: None,
            location: location.clone(),
            stamp,
        };
        if let Some(model) = &chat.last_used_model {
            meta.push_model(model);
        }
        Some(LoadedSession { meta, transcript: folded.transcript, skipped_lines: folded.skipped })
    }
}

/// The `native_id` of a store: its chat directory name (a chat id or an ACP session id).
fn native_id(store_db: &Path) -> String {
    store_db.parent().and_then(Path::file_name).and_then(|name| name.to_str()).unwrap_or_default().to_owned()
}

/// The `cwd` and `title` of an ACP session's `meta.json`; both absent for a chat.
#[derive(Default)]
struct Sidecar {
    cwd: Option<String>,
    title: Option<String>,
}

fn read_sidecar(dir: &Path) -> Sidecar {
    let Ok(bytes) = std::fs::read(dir.join("meta.json")) else { return Sidecar::default() };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else { return Sidecar::default() };
    let field = |name: &str| {
        value
            .get(name)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    Sidecar { cwd: field("cwd"), title: field("title") }
}

impl HistorySource for CursorSource {
    fn agent_id(&self) -> &AgentId {
        &self.agent_id
    }

    fn watch_roots(&self) -> Vec<PathBuf> {
        self.chats_dir().into_iter().chain(self.acp_dir()).collect()
    }

    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError> {
        // `chats/<md5>/<chat>/store.db` is two directory levels below `chats/`; `acp-sessions/<id>/store.db` one.
        let chats = match self.chats_dir() {
            Some(dir) => scan_files(&dir, 2, &is_store)?,
            None => Vec::new(),
        };
        let acp = match self.acp_dir() {
            Some(dir) => scan_files(&dir, 1, &is_store)?,
            None => Vec::new(),
        };
        let mut found: Vec<ScanEntry> = chats
            .into_iter()
            .chain(acp)
            .filter_map(|entry| {
                let stamp = database_stamp(entry.location.path())?;
                Some(ScanEntry { location: entry.location, stamp })
            })
            .collect();
        found.sort_by(|a, b| a.location.cmp(&b.location));
        Ok(found)
    }

    fn locate(&self, changed: &Path) -> Option<SourceLocation> {
        match changed.file_name()?.to_str()? {
            "store.db" => Some(SourceLocation::file(changed)),
            "meta.json" => {
                let store = changed.with_file_name("store.db");
                store.is_file().then(|| SourceLocation::file(store))
            }
            _ => None,
        }
    }

    fn read_meta(&self, entry: &ScanEntry) -> Result<Option<SessionMeta>, HistoryError> {
        Ok(self
            .read(&entry.location, entry.stamp, false)
            .filter(|loaded| loaded.meta.message_count > 0)
            .map(|loaded| loaded.meta))
    }

    fn load(&self, location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        let stamp = database_stamp(location.path())
            .ok_or_else(|| HistoryError::NotFound(location.path().display().to_string()))?;
        self.read(location, stamp, true)
            .ok_or_else(|| HistoryError::NotFound(location.path().display().to_string()))
    }
}

/// Whether `path` is a conversation store (`store.db`).
fn is_store(path: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()) == Some("store.db")
}
