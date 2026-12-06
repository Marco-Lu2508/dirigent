//! Session extras of agents that pursue goals, run autonomously and refine themselves (Prime first), and the
//! commands the UI sends for them. Names are generic so other agents can report the same concepts.

use serde::{Deserialize, Serialize};

use crate::schedule::{ScheduleDelivery, ScheduledJob};

/// State of a goal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalStatus {
    /// No objective is being pursued.
    Idle,
    /// Being pursued.
    Active,
    /// Paused by the user.
    Paused,
    /// Stopped because the token budget ran out.
    BudgetLimited,
    /// Reached.
    Complete,
    /// Stopped by an error.
    Error,
    /// A status this build does not know.
    #[serde(other)]
    Other,
}

/// The session's goal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoalInfo {
    /// Identifier, if the agent has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// What the agent works towards.
    pub objective: String,
    /// State.
    pub status: GoalStatus,
    /// Token budget; `None` is unlimited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_budget: Option<u64>,
    /// Tokens used so far.
    #[serde(default)]
    pub tokens_used: u64,
    /// Seconds spent so far.
    #[serde(default)]
    pub time_used_seconds: u64,
    /// Turns the agent started by itself to continue.
    #[serde(default)]
    pub continuations_used: u64,
    /// Why the status last changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_reason: Option<String>,
    /// The last error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

/// Limits of autonomous continuation; `None` is unlimited.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutonomyLimits {
    /// Most continuations.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_continuations: Option<u64>,
    /// Most turns.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_turns: Option<u64>,
    /// Most tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    /// Longest run, in milliseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

/// The agent's autonomy settings and counters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutonomyInfo {
    /// Whether the agent continues on its own.
    pub enabled: bool,
    /// Its limits.
    pub limits: AutonomyLimits,
    /// Continuations so far.
    pub continuations_used: u64,
    /// Turns so far.
    pub turns_used: u64,
    /// Tokens so far.
    pub tokens_used: u64,
    /// Checks that must pass before it continues.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gates: Vec<String>,
    /// The check that stopped it last.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_gate_failure: Option<String>,
}

/// State of a refinement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefinementStatus {
    /// Running.
    Running,
    /// Done.
    Complete,
    /// Failed.
    Failed,
    /// A status this build does not know.
    #[serde(other)]
    Other,
}

/// The latest refinement of the agent's instructions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefinementInfo {
    /// State.
    pub status: RefinementStatus,
    /// What changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// The edits it applied.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applied_edits: Vec<String>,
    /// Why it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Goal commands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GoalCommand {
    /// Set the objective.
    Set {
        /// The objective.
        objective: String,
        /// Token budget; `None` is unlimited.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token_budget: Option<u64>,
    },
    /// Pause it.
    Pause,
    /// Resume it.
    Resume,
    /// Clear it.
    Clear,
    /// Report it again (`GoalUpdated` follows).
    Status,
}

/// Autonomy commands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AutonomyCommand {
    /// Turn it on with these limits.
    On {
        /// The limits.
        limits: AutonomyLimits,
    },
    /// Turn it off.
    Off,
    /// Report it again (`AutonomyUpdated` follows).
    Status,
}

/// Commands for the session's own heartbeat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HeartbeatCommand {
    /// Set it.
    Set {
        /// Schedule, for example `every 30m`.
        schedule: String,
        /// The prompt.
        prompt: String,
        /// How it reaches the session.
        delivery: ScheduleDelivery,
    },
    /// Pause it.
    Pause,
    /// Resume it.
    Resume,
    /// Remove it.
    Clear,
    /// Read it (`ExtensionResult::Heartbeat`).
    Get,
}

/// A session command beyond prompts: goals, autonomy, refinement and heartbeats.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum ExtensionCommand {
    /// Needs `capabilities.goals`.
    Goal(GoalCommand),
    /// Needs `capabilities.autonomy`.
    Autonomy(AutonomyCommand),
    /// Needs `capabilities.refinement`.
    Refine {
        /// What to refine.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        instructions: Option<String>,
    },
    /// Needs `capabilities.heartbeats`.
    Heartbeat(HeartbeatCommand),
}

/// Answer to an [`ExtensionCommand`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum ExtensionResult {
    /// Accepted; state changes arrive as events.
    Done,
    /// The session's heartbeat, for `HeartbeatCommand::Get`.
    Heartbeat(Option<ScheduledJob>),
}

/// File formats of a session export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    /// A self-contained HTML page.
    Html,
    /// The agent's JSON Lines record.
    Jsonl,
    /// A Markdown document of the transcript (P2 SES-05).
    Markdown,
}
