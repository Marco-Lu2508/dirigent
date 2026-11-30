//! Tolerant payload mirrors. Every field is optional or defaulted, and unknown fields are ignored, so a newer
//! daemon can add data without breaking these types.

use serde::Deserialize;
use serde_json::Value;

use super::{PROTOCOL_NAME, PROTOCOL_VERSION, TESTED_SCHEMA_REVISION};

/// Unlimited sentinel used by Prime for autonomy and budget limits (`Number.MAX_SAFE_INTEGER`).
const UNLIMITED: u64 = 9_007_199_254_740_991;

/// Clamps a limit to `None` when it is Prime's unlimited sentinel (`2^53 - 1`).
#[must_use]
pub fn limit(n: u64) -> Option<u64> {
    if n >= UNLIMITED { None } else { Some(n) }
}

/// The `daemon_hello` frame, which the daemon sends first on every connection.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Hello {
    /// Protocol identity: `name` and `version`.
    pub protocol: ProtocolWire,
    /// Schema identifier, for logging only.
    pub schema_id: Option<String>,
    /// Schema revision, for the compatibility warning.
    pub schema_revision: Option<u32>,
    /// Prime release version, for logging.
    pub app_version: Option<String>,
    /// Capabilities the server advertises.
    pub server_capabilities: Vec<String>,
    /// Client id assigned by the daemon.
    pub client_id: Option<String>,
}

/// Protocol identity carried by hello and envelopes.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct ProtocolWire {
    /// Protocol name, normally `prime-agent.daemon`.
    pub name: String,
    /// Protocol version.
    pub version: u32,
}

impl Hello {
    /// True for protocol `prime-agent.daemon` version 7. Schema revisions do not affect compatibility.
    #[must_use]
    pub fn is_compatible(&self) -> bool {
        self.protocol.name == PROTOCOL_NAME && self.protocol.version == PROTOCOL_VERSION
    }

    /// A warning for a schema revision that differs from the one Dirigent was tested against. `None` when the
    /// revision matches or is not reported.
    #[must_use]
    pub fn compat_warning(&self) -> Option<String> {
        match self.schema_revision {
            Some(rev) if rev != TESTED_SCHEMA_REVISION => Some(format!(
                "daemon schema revision {rev} differs from the tested revision {TESTED_SCHEMA_REVISION}"
            )),
            _ => None,
        }
    }
}

/// Error codes of `errorInfo`. Unknown codes map to `Unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    /// The session has no working directory.
    MissingSessionCwd,
    /// The saved session file does not exist.
    SessionImportFileNotFound,
    /// Another worker already holds the session.
    SessionAlreadyActive,
    /// The session is being recovered.
    SessionRecovering,
    /// The daemon is restarting for an update.
    UpdateRestarting,
    /// The command may or may not have run.
    CommandResultUncertain,
    /// The update was refused.
    UpdatePrepareRefused,
    /// The model provider has no credentials.
    ModelProviderUnauthenticated,
    /// The worker is overloaded.
    WorkerOverloaded,
    /// A code this mirror does not know.
    Unknown,
}

impl ErrorCode {
    /// Maps a wire code to its variant. Never fails.
    #[must_use]
    pub fn from_wire(code: &str) -> Self {
        match code {
            "missing_session_cwd" => Self::MissingSessionCwd,
            "session_import_file_not_found" => Self::SessionImportFileNotFound,
            "session_already_active" => Self::SessionAlreadyActive,
            "session_recovering" => Self::SessionRecovering,
            "update_restarting" => Self::UpdateRestarting,
            "command_result_uncertain" => Self::CommandResultUncertain,
            "update_prepare_refused" => Self::UpdatePrepareRefused,
            "model_provider_unauthenticated" => Self::ModelProviderUnauthenticated,
            "worker_overloaded" => Self::WorkerOverloaded,
            _ => Self::Unknown,
        }
    }
}

/// The typed refusal attached to a failed response as `errorInfo`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorInfo {
    /// Wire code, kept as text so unknown codes survive.
    pub code: String,
    /// Session file that the refusal names, when present.
    #[serde(default)]
    pub session_path: Option<String>,
    /// Worker that already holds the session, for `session_already_active`.
    #[serde(default)]
    pub active_session_id: Option<String>,
    /// Provider name, for `model_provider_unauthenticated`.
    #[serde(default)]
    pub provider: Option<String>,
}

impl ErrorInfo {
    /// The typed code of this refusal.
    #[must_use]
    pub fn kind(&self) -> ErrorCode {
        ErrorCode::from_wire(&self.code)
    }
}

/// Event metadata: sequence and cursor of a `session_event` frame.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EventMeta {
    /// Event id, `<activeSessionId>:<n>`.
    pub id: String,
    /// Worker id of the session.
    pub active_session_id: String,
    /// Gap-free per-session sequence number.
    pub sequence: u64,
    /// Cursor for resuming.
    pub cursor: ResumeCursor,
    /// Emission time, as the daemon wrote it.
    pub emitted_at: String,
}

/// A resume cursor: a worker generation and a sequence within it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct ResumeCursor {
    /// Worker generation.
    pub generation: String,
    /// Sequence within the generation.
    pub sequence: u64,
}

/// Replay status of an attach: whether events after the cursor were available.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReplayInfo {
    /// `complete`, `partial` or `unavailable`.
    pub status: String,
    /// Reason for a non-complete status.
    pub reason: Option<String>,
    /// Sequence the replay reaches.
    pub to_sequence: u64,
}

/// A session row in the list and roster.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SummaryWire {
    /// Worker id.
    pub active_session_id: String,
    /// Session id (`UUIDv7`).
    pub session_id: Option<String>,
    /// Working directory.
    pub cwd: Option<String>,
    /// Activity label, such as `idle` or `running`.
    pub activity: Option<String>,
    /// Name set by the user or the daemon.
    pub name: Option<String>,
    /// Lifecycle: `draft`, `live` or `archived`.
    pub lifecycle: Option<String>,
    /// Creation time as text.
    pub created: Option<String>,
    /// Session file on disk.
    pub session_file: Option<String>,
    /// Whether the agent is streaming.
    pub is_streaming: bool,
    /// Usage totals, kept raw.
    pub usage: Option<Value>,
}

/// The connection state of a session (`snapshot.state`). Only the fields Dirigent reads are typed.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ConnectionStateWire {
    /// Model object, kept raw.
    pub model: Option<Value>,
    /// Current thinking level.
    pub thinking_level: Option<String>,
    /// Whether the agent is streaming.
    pub is_streaming: bool,
    /// Whether compaction is running.
    pub is_compacting: bool,
    /// Whether automatic compaction is on.
    pub auto_compaction_enabled: bool,
    /// Number of compactions so far.
    pub compaction_count: u64,
    /// Current goal.
    pub goal: Option<GoalWire>,
    /// Session file on disk.
    pub session_file: Option<String>,
    /// Session id.
    pub session_id: Option<String>,
    /// Thinking levels the model offers, in order.
    pub available_thinking_levels: Vec<String>,
    /// Number of messages.
    pub message_count: u64,
    /// Context usage, kept raw.
    pub context_usage: Option<Value>,
}

/// A goal (`GoalState`). Unknown statuses keep their text.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GoalWire {
    /// Whether the goal is active.
    pub active: bool,
    /// `idle`, `active`, `paused`, `budget_limited`, `complete` or `error`.
    pub status: String,
    /// Goal id.
    pub goal_id: Option<String>,
    /// Objective text.
    pub objective: Option<String>,
    /// Token budget, or `None` for no budget.
    pub token_budget: Option<u64>,
    /// Tokens used so far.
    pub tokens_used: u64,
    /// Elapsed goal time in seconds.
    pub time_used_seconds: u64,
    /// Continuations used so far.
    pub continuations_used: u64,
    /// Reason for the last transition.
    pub last_reason: Option<String>,
    /// Last error text.
    pub last_error: Option<String>,
}

/// Autonomy status (`autonomous_status` details). Limits use [`limit`] to decode the unlimited sentinel.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AutonomyStatusWire {
    /// Whether autonomy is on.
    pub enabled: bool,
    /// Continuations used so far.
    pub continuations_used: u64,
    /// Turns used so far.
    pub turns_used: u64,
    /// Tokens used so far.
    pub tokens_used: u64,
    /// Limits, as raw numbers. Apply [`limit`] to each.
    pub limits: AutonomyLimitsWire,
    /// Gate commands that must pass before a continuation counts.
    pub gates: AutonomyGatesWire,
    /// Output of the last failed gate.
    pub last_gate_failure: Option<String>,
}

/// The gates of an autonomy status. Only the command list is read.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AutonomyGatesWire {
    /// Gate commands.
    pub commands: Vec<String>,
}

/// The raw autonomy limits. `9007199254740991` or an absent field means unlimited.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AutonomyLimitsWire {
    /// Maximum continuations.
    pub max_continuations: Option<u64>,
    /// Maximum turns.
    pub max_turns: Option<u64>,
    /// Maximum tokens.
    pub max_tokens: Option<u64>,
    /// Timeout in milliseconds.
    pub timeout_ms: Option<u64>,
}

/// A roster row (`AgentRosterEntry`).
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RosterEntryWire {
    /// Agent id: the session id, or `parent#child` for sub-agents.
    pub agent_id: String,
    /// `running`, `idle` or `inactive`.
    pub status: String,
    /// Status label for display.
    pub status_label: Option<String>,
    /// Summary, kept raw.
    pub summary: Option<Value>,
    /// Worker id.
    pub worker_id: Option<String>,
}

/// A heartbeat or cron job (`AgentCronJob`).
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CronJobWire {
    /// Job id.
    pub id: String,
    /// `active`, `paused`, `completed` or `cancelled`.
    pub status: String,
    /// Prompt sent on each run.
    pub prompt: String,
    /// Worker id of the session.
    pub active_session_id: String,
    /// Schedule, kept raw (`kind`, `expression`, `intervalMs`).
    pub schedule: Value,
    /// Number of runs.
    pub run_count: u64,
    /// Next run time as text.
    pub next_run_at: Option<String>,
}

/// A sub-agent row (`rlm_child_update.child`).
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChildRowWire {
    /// Child id.
    pub id: String,
    /// Worker id of the child session.
    pub active_session_id: String,
    /// Label.
    pub label: Option<String>,
    /// `running`, `done`, `error` or `cancelled`.
    pub status: String,
    /// Duration in milliseconds.
    pub duration_ms: u64,
    /// Parent child id, for nested children.
    pub parent_id: Option<String>,
    /// Answer preview.
    pub answer_preview: Option<String>,
    /// Error text.
    pub error: Option<String>,
}

/// The result of a `compaction_end` event.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CompactionEndWire {
    /// `manual`, `threshold` or `overflow`.
    pub reason: String,
    /// Whether the compaction was aborted.
    pub aborted: bool,
    /// Whether the agent retries after this.
    pub will_retry: bool,
    /// Error message, if any.
    pub error_message: Option<String>,
    /// Summary text, when the compaction succeeded.
    pub summary: Option<String>,
    /// Tokens before compaction.
    pub tokens_before: u64,
}

/// The result of a `refine_complete` event.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RefinementResultWire {
    /// Refinement id.
    pub id: String,
    /// Summary text.
    pub summary: String,
    /// Rationale text.
    pub rationale: String,
    /// Expected outcome text.
    pub expected_outcome: String,
    /// Rollback id, if this refinement undid another.
    pub rollback_of: Option<String>,
}

/// A saved session as listed by `list_saved_sessions`.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SavedSessionWire {
    /// Session file path.
    pub path: String,
    /// Session id.
    pub session_id: Option<String>,
    /// Working directory.
    pub cwd: Option<String>,
    /// Name.
    pub name: Option<String>,
    /// First user message, for display.
    pub first_message: Option<String>,
    /// Last modification as text.
    pub modified: Option<String>,
}
