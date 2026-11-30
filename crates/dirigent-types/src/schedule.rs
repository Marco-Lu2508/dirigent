//! Scheduled prompts an agent runs by itself: Prime heartbeats (per session or daemon-wide) and Hermes cron jobs.

use serde::{Deserialize, Serialize};

/// State of a scheduled job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleStatus {
    /// Runs on schedule.
    Active,
    /// Paused by the user.
    Paused,
    /// Ran its last time.
    Completed,
    /// Stopped for good.
    Cancelled,
    /// A status this build does not know.
    #[serde(other)]
    Other,
}

/// How a run reaches its session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleDelivery {
    /// Steered into the running turn, or sent as a prompt when idle (Prime's default).
    Steer,
    /// Sent as the next prompt after the running turn.
    FollowUp,
    /// Run in a new session of its own (Hermes cron).
    NewSession,
}

/// One scheduled job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduledJob {
    /// Identifier the agent gave it.
    pub id: String,
    /// Display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Schedule as the agent writes it: `every 30m`, a cron expression or a single time.
    pub schedule: String,
    /// The prompt it sends.
    pub prompt: String,
    /// State.
    pub status: ScheduleStatus,
    /// How a run reaches its session, when the agent says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<ScheduleDelivery>,
    /// The session handle the job belongs to (Prime heartbeats); `None` for agent-wide jobs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// Next run, milliseconds since the Unix epoch (drivers convert RFC 3339 times).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_run_at_ms: Option<i64>,
    /// Last run, milliseconds since the Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_at_ms: Option<i64>,
    /// Runs so far.
    #[serde(default)]
    pub run_count: u64,
    /// Error of the last run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

/// A job to create (`id: None`) or update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleDraft {
    /// The job to update; `None` creates one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Schedule as the agent accepts it.
    pub schedule: String,
    /// The prompt.
    pub prompt: String,
    /// How a run reaches its session; `None` uses the agent's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<ScheduleDelivery>,
}

/// What the user can do with a scheduled job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleAction {
    /// Pause it.
    Pause,
    /// Resume it.
    Resume,
    /// Run it once now (Hermes trigger).
    RunNow,
    /// End it; it never runs again (Prime stop, Hermes cancel).
    Stop,
    /// Remove it.
    Delete,
}

/// State of one run of a scheduled job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleRunStatus {
    /// Running.
    Running,
    /// Succeeded.
    Succeeded,
    /// Failed.
    Failed,
    /// Cancelled.
    Cancelled,
    /// A status this build does not know.
    #[serde(other)]
    Other,
}

/// One run of a scheduled job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleRun {
    /// Identifier.
    pub id: String,
    /// The job.
    pub job_id: String,
    /// State.
    pub status: ScheduleRunStatus,
    /// Start, milliseconds since the Unix epoch.
    pub started_at_ms: i64,
    /// End.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at_ms: Option<i64>,
    /// The agent's session the run used, when it made one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_session_id: Option<String>,
    /// Error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
