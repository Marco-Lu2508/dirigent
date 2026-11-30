//! Bodies of the history routes.

use dirigent_types::{
    AgentId, HistoryFilter, HistoryHit, HistorySession, HistorySourceStatus, TranscriptItem,
};
use serde::{Deserialize, Serialize};

/// Body of [`crate::routes::HISTORY_LIST`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryListRequest {
    /// Filters.
    pub filter: HistoryFilter,
    /// `next_cursor` of the previous page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// Page size, 1 to 500; default 200.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// Response of [`crate::routes::HISTORY_LIST`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryListResponse {
    /// Sessions, newest first.
    pub sessions: Vec<HistorySession>,
    /// Cursor of the next page; `None` on the last page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// Body of [`crate::routes::HISTORY_SEARCH`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistorySearchRequest {
    /// Query text, at most 512 bytes.
    pub query: String,
    /// Filters.
    #[serde(default)]
    pub filter: HistoryFilter,
    /// Most sessions, 1 to 100; default 50.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// Response of [`crate::routes::HISTORY_SEARCH`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistorySearchResponse {
    /// One hit per session, best first.
    pub hits: Vec<HistoryHit>,
    /// Time the search took.
    pub took_ms: u32,
}

/// Names a history session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryRef {
    /// `agent_id:native_id`.
    pub key: String,
}

/// Response of [`crate::routes::HISTORY_TRANSCRIPT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryTranscriptResponse {
    /// The session.
    pub session: HistorySession,
    /// Its transcript.
    pub items: Vec<TranscriptItem>,
    /// Lines of the agent's file that could not be read.
    #[serde(default)]
    pub skipped_lines: u32,
}

/// Progress of a running index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryProgress {
    /// Sessions done.
    pub done: u32,
    /// Sessions in total.
    pub total: u32,
}

/// Response of [`crate::routes::HISTORY_STATUS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryStatusResponse {
    /// Index revision; `GlobalEvent::HistoryChanged` carries the next ones.
    pub revision: u64,
    /// Progress while indexing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<HistoryProgress>,
    /// Every source.
    pub sources: Vec<HistorySourceStatus>,
    /// History is switched off (`DIRIGENT_HISTORY=0`).
    #[serde(default)]
    pub disabled: bool,
}

/// Body of [`crate::routes::HISTORY_REFRESH`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryRefreshRequest {
    /// One agent; `None` rescans all.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<AgentId>,
}
