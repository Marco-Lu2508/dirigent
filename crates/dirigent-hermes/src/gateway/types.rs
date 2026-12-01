//! Typed subset of the gateway's answers (reference §3.1 and §3.3, checked against the gateway's `OpenRPC` file and
//! its native HTTP routers). Only the fields Dirigent reads are listed: unknown fields are ignored and a missing field
//! decodes to its default, so a newer or older Hermes still parses. Timestamps keep the type Hermes sends.

use serde::Deserialize;
use serde_json::Value;

/// `runtime.describe`: who answers and what the gateway offers.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RuntimeDescription {
    /// Id of the gateway instance.
    pub instance_id: String,
    /// Profile the answering gateway was started for.
    pub profile_id: String,
    /// Changes whenever the gateway restarts.
    pub authority_epoch: u64,
    /// Capability names, for example `session-transcript-v1`.
    pub capabilities: Vec<String>,
    /// What `session.create` accepts.
    pub session_create: SessionCreateDescriptor,
}

/// The sources and parameters `session.create` accepts.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SessionCreateDescriptor {
    /// Session sources the gateway accepts, for example `acp`.
    pub sources: Vec<String>,
    /// Parameter names `session.create` understands.
    pub parameters: Vec<String>,
}

impl RuntimeDescription {
    /// Whether the gateway lists `name` as a capability.
    #[must_use]
    pub fn has_capability(&self, name: &str) -> bool {
        self.capabilities.iter().any(|capability| capability == name)
    }
}

/// `profiles.list`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ProfileList {
    /// One row per served profile.
    pub profiles: Vec<ProfileRow>,
    /// Names the machine that answered.
    pub install_id: String,
}

/// One profile of a Hermes installation.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ProfileRow {
    /// Profile name as passed to `-p`.
    pub name: String,
    /// The profile's home directory on the Hermes host.
    pub path: String,
    /// True for the root profile.
    pub is_default: bool,
    /// Configured model, when set.
    pub model: Option<String>,
    /// Configured provider, when set.
    pub provider: Option<String>,
    /// Free-text description of the profile.
    pub description: String,
    /// Name to show instead of `name`, when set.
    pub display_name: String,
    /// Number of skills of the profile.
    pub skill_count: u64,
}

/// `session.list` with `scope: "stored"`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SessionListPage {
    /// The sessions of this page, most recent first.
    pub sessions: Vec<SessionRow>,
    /// `stored` or `live`.
    pub scope: String,
    /// Cursor of the next page; `None` on the last one.
    pub next_cursor: Option<String>,
}

/// One session of a listing.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SessionRow {
    /// Stable session id.
    pub session_id: String,
    /// Id of the stored row (equals `session_id` for stored sessions).
    pub id: String,
    /// Title, empty when none was set.
    pub title: String,
    /// Where the session came from: `acp`, `cli`, `tui`, `cron`, `subagent`, a platform name...
    pub source: Option<String>,
    /// Start time in Unix seconds.
    pub started_at: Option<f64>,
    /// Last activity in Unix seconds.
    pub last_active_at: Option<f64>,
    /// Number of stored messages.
    pub message_count: u64,
    /// True while a turn runs.
    pub running: bool,
    /// Model of the session.
    pub model: Option<String>,
    /// Working directory of the session.
    pub cwd: Option<String>,
    /// First words of the conversation.
    pub preview: Option<String>,
}

/// `session.transcript`: one page of a stored conversation.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct StoredTranscriptPage {
    /// The session the rows belong to.
    pub session_id: String,
    /// The display rows of this page.
    pub rows: Vec<StoredTranscriptRow>,
    /// Cursor of the next page; `None` when there is none.
    pub next_cursor: Option<String>,
    /// True when the cursor no longer matched and the page starts again from the first row.
    pub reset: bool,
}

/// One display row of a stored conversation (`row_kind` is `message` or `compaction`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct StoredTranscriptRow {
    /// `user`, `assistant`, `tool` or `system`.
    pub role: String,
    /// `message` or `compaction`.
    pub row_kind: String,
    /// Plain text of the row.
    pub text: Option<String>,
    /// Structured content (parts), when the row has any.
    pub content: Option<Value>,
    /// Tool call this row answers or starts.
    pub tool_call_id: Option<String>,
    /// Tool name for tool rows.
    pub name: Option<String>,
    /// Tool arguments for tool rows.
    pub args: Option<Value>,
    /// Reasoning text of an assistant row.
    pub reasoning: Option<String>,
    /// Reasoning content of an assistant row; shown instead of `reasoning` when both exist.
    pub reasoning_content: Option<String>,
    /// Id of the stored row the display row comes from (tool rows carry none).
    pub row_id: Option<i64>,
    /// Row time in Unix seconds.
    pub timestamp: Option<f64>,
    /// Hermes' display kind: `steer`, `failed_turn`, `content_refused`...
    pub display_kind: Option<String>,
    /// Number of messages a compaction row replaced.
    pub compacted_messages: Option<u64>,
    /// True when the row was cut to fit the page size limit.
    pub truncated: Option<bool>,
}

/// `subagent.list`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SubagentList {
    /// Live children of the session.
    pub subagents: Vec<SubagentRow>,
}

/// One delegated child of a session.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SubagentRow {
    /// Id used by `subagent.steer` and `subagent.interrupt`.
    pub subagent_id: String,
    /// Parent child, `None` for a direct child of the session.
    pub parent_id: Option<String>,
    /// Goal the child works on.
    pub goal: Option<String>,
    /// Model of the child.
    pub model: Option<String>,
    /// `queued`, `running`, `completed`, `failed`, `error`, `timeout` or `interrupted`.
    pub status: Option<String>,
    /// Tools the child has called so far.
    pub tool_count: Option<u64>,
    /// Name of the last tool it called.
    pub last_tool: Option<String>,
    /// Whether `subagent.steer` is accepted right now.
    pub accepting_steer: Option<bool>,
    /// Session that stores the child's own conversation.
    pub child_session_id: Option<String>,
}

/// `model.options` and `GET /api/model/options`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ModelOptions {
    /// Providers with their models and authentication state.
    pub providers: Vec<ModelProvider>,
    /// Current model.
    pub model: String,
    /// Current provider.
    pub provider: String,
}

/// One model provider.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ModelProvider {
    /// Provider id.
    pub slug: String,
    /// Name to show.
    pub name: String,
    /// Model ids on offer.
    pub models: Vec<String>,
    /// Whether credentials for the provider are configured.
    pub authenticated: Option<bool>,
    /// How the provider authenticates: `api_key`, `oauth`...
    pub auth_type: Option<String>,
    /// True for the provider in use.
    pub is_current: Option<bool>,
    /// Hint from Hermes, for example why the provider is unavailable.
    pub warning: Option<String>,
}
