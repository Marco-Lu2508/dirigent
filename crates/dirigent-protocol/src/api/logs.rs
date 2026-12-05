//! Request and response bodies of the log routes (`routes/logs.rs`). Every body derives `Debug, Clone, PartialEq, Eq,
//! Serialize, Deserialize`.

use dirigent_types::{LogEntry, LogLevel};
use serde::{Deserialize, Serialize};

/// Query of [`crate::routes::LOG_QUERY`], sent as the URL query string.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogQuery {
    /// Substring filter on message and target; empty matches everything.
    #[serde(default)]
    pub q: String,
    /// Only entries at this level or more severe; `None` means all levels.
    #[serde(default)]
    pub level: Option<LogLevel>,
    /// Only entries with a sequence number greater than this.
    #[serde(default)]
    pub since: Option<u64>,
    /// Page size, at most 1,000.
    #[serde(default)]
    pub limit: u32,
}

/// Response of [`crate::routes::LOG_QUERY`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogPage {
    /// Matching entries, oldest first.
    pub entries: Vec<LogEntry>,
    /// Sequence number to pass as `since` for the next page; `None` when the page is the last.
    #[serde(default)]
    pub next: Option<u64>,
}
