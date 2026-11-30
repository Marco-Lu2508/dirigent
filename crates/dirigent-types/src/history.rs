//! Cross-agent session history as lists and search results show it (SES-02, SES-03).

use serde::{Deserialize, Serialize};

use crate::context::TokenUsage;
use crate::ids::{AgentId, SessionId};

/// A session from any agent's history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistorySession {
    /// `agent_id:native_id`; agent ids never contain `:`.
    pub key: String,
    /// The agent whose store holds it (its catalog id).
    pub agent_id: AgentId,
    /// The agent's own session id, what its resume accepts.
    pub native_id: String,
    /// Title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Working directory the agent recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The nearest ancestor of `cwd` with a `.git`, else `cwd`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Git branch at the start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_branch: Option<String>,
    /// Models used, in order of first use.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
    /// First activity, milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// Last activity, milliseconds since the Unix epoch.
    pub updated_at_ms: i64,
    /// User and agent messages.
    pub message_count: u32,
    /// Tokens over the whole session.
    #[serde(default)]
    pub usage: TokenUsage,
    /// Key of the session that started this sub-agent session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_key: Option<String>,
    /// The Dirigent session that drove it, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dirigent_session: Option<SessionId>,
    /// Whether `HISTORY_OPEN` can continue it with the agent (false for sub-agent, scheduled and messaging
    /// sessions, and for agents that cannot resume).
    #[serde(default)]
    pub resumable: bool,
}

/// Filters of history lists and searches; empty lists and `None` mean "any".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryFilter {
    /// Agents.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<AgentId>,
    /// Project path; matches the project and every folder below it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Models.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
    /// Updated at or after, milliseconds since the Unix epoch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_from_ms: Option<i64>,
    /// Updated at or before.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_to_ms: Option<i64>,
}

/// A text excerpt with highlighted ranges. Never HTML: the UI renders `text` as text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistorySnippet {
    /// The excerpt.
    pub text: String,
    /// Byte ranges `[start, end)` into `text` to highlight.
    #[serde(default)]
    pub highlights: Vec<[u32; 2]>,
}

/// One search result: a session and where it matched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryHit {
    /// The session.
    pub session: HistorySession,
    /// Index of the first transcript item of the matching turn; `None` when the title matched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_index: Option<u32>,
    /// The matching excerpt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<HistorySnippet>,
}

/// State of one agent's history source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistorySourceStatus {
    /// The agent.
    pub agent_id: AgentId,
    /// Folders or files it reads.
    pub roots: Vec<String>,
    /// Sessions indexed.
    pub sessions: u32,
    /// Locations that could not be read.
    pub failed: u32,
    /// Whether file changes are watched; `false` means polled every 60 seconds.
    pub watching: bool,
    /// Last full scan, milliseconds since the Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_scan_ms: Option<i64>,
}
