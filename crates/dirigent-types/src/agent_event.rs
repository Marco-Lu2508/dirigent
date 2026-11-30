//! Events of an agent's long-lived service that belong to no single Dirigent session (Prime daemon, Hermes
//! gateway). Drivers publish them through `AgentDriver::agent_events`; the server forwards them as
//! `GlobalEvent::Agent`.

use serde::{Deserialize, Serialize};

use crate::agent::AgentRuntimeStatus;
use crate::ids::{AgentId, SessionId};

/// An agent-wide event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentEvent {
    /// The agent.
    pub agent_id: AgentId,
    /// What happened.
    pub kind: AgentEventKind,
}

/// What happened in an agent's service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum AgentEventKind {
    /// Connection, version or features changed; the server also stores it in `AgentInfo::runtime`.
    Status(AgentRuntimeStatus),
    /// The roster changed: `changed` entries are inserted or replace the entry with the same key, `removed` keys
    /// go. With `resync`, `changed` is the whole roster.
    RosterUpdated {
        /// New or changed entries.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        changed: Vec<RosterEntry>,
        /// Keys of removed entries.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        removed: Vec<String>,
        /// `changed` is complete.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        resync: bool,
    },
    /// The agent-wide list of scheduled jobs changed; clients refetch `admin/schedules`.
    SchedulesChanged,
    /// The agent's model inventory changed; clients refetch `admin/models` and the session controls.
    ModelCatalogChanged,
}

/// Activity of a roster entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RosterStatus {
    /// Working on a turn.
    Running,
    /// Loaded and waiting.
    Idle,
    /// Not loaded.
    Inactive,
    /// A status this build does not know.
    #[serde(other)]
    Other,
}

/// One session of the agent's service, including sessions started elsewhere (the agent's own UI, other
/// clients) and sub-agents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterEntry {
    /// Key, unique within the roster.
    pub key: String,
    /// Name.
    pub name: String,
    /// Activity.
    pub status: RosterStatus,
    /// What it is doing, as the agent words it.
    #[serde(default)]
    pub activity: String,
    /// Working directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The entry that started it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_key: Option<String>,
    /// Nesting depth; 0 for top-level sessions.
    #[serde(default)]
    pub depth: u32,
    /// Model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Last activity, milliseconds since the Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_activity_at_ms: Option<i64>,
    /// Live handle to attach to (`AgentBinding::handle`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle: Option<String>,
    /// File to resume from (`AgentBinding::resume_path`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_path: Option<String>,
    /// The Dirigent session bound to it, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionId>,
}
