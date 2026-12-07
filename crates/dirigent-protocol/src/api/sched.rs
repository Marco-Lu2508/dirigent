//! Bodies of the automation, schedule, personal agent and hand-off routes (P3, `CS15a`). Automation drafts and automations
//! are the `dirigent-types` values; the rest is defined here because the protocol crate does not depend on
//! `dirigent-sched`.

use dirigent_types::{Automation, RunState, ScheduleRow, ScheduleSource};
use serde::{Deserialize, Serialize};

/// Response of [`crate::routes::AUTOMATIONS`] (`GET`): one page of automations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationListResponse {
    /// The automations of this page, in id order.
    pub items: Vec<Automation>,
    /// Cursor of the next page; `None` when the list is exhausted.
    pub next_cursor: Option<String>,
}

/// Response of [`crate::routes::AUTOMATION_PREVIEW`] (`GET`): the next instants.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationPreviewResponse {
    /// RFC 3339 UTC instants, in order.
    pub instants: Vec<String>,
}

/// Response of [`crate::routes::AUTOMATION_RUN`] (`POST`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationRunResponse {
    /// Identifier of the run row that was started.
    pub run_id: String,
}

/// One run of an automation, as shown in its history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationRun {
    /// Identifier of the run row.
    pub id: String,
    /// The automation the run belongs to.
    pub automation_id: String,
    /// The scheduled instant the run belongs to, RFC 3339 UTC.
    pub fire_at_utc: String,
    /// Current state of the run.
    pub state: RunState,
    /// When the run started, RFC 3339 UTC.
    pub started_at_utc: String,
    /// When the run finished, RFC 3339 UTC; `None` while it runs.
    pub finished_at_utc: Option<String>,
    /// The error text of a failed run.
    pub error: Option<String>,
}

/// Response of [`crate::routes::AUTOMATION_RUNS`] (`GET`): one page of run history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationRunsResponse {
    /// The runs of this page, newest fire first.
    pub items: Vec<AutomationRun>,
    /// Cursor of the next page (a fire instant in Unix milliseconds); `None` when exhausted.
    pub next_cursor: Option<i64>,
}

/// A source that failed while the schedule list was read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleSourceError {
    /// The source that failed.
    pub source: ScheduleSource,
    /// Text safe to show to the user.
    pub message: String,
}

/// Response of [`crate::routes::SCHEDULES`] (`GET`): the merged list. A failed source is listed in `errors` and
/// the rows of the other sources are still returned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleListResponse {
    /// Rows of the sources that answered.
    pub rows: Vec<ScheduleRow>,
    /// One entry per failed source.
    pub errors: Vec<ScheduleSourceError>,
}

/// The brain of a personal agent: the agent definition and an optional profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainRefBody {
    /// Identifier of the agent definition.
    pub agent_id: String,
    /// Optional profile of that agent.
    pub profile: Option<String>,
}

/// A personal agent as sent to clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalAgentBody {
    /// Generated identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Persona text.
    pub persona: String,
    /// Rules, one per line.
    pub rules: String,
    /// The current brain.
    pub brain: BrainRefBody,
    /// Creation time, Unix milliseconds.
    pub created_at_ms: i64,
    /// Last change time, Unix milliseconds.
    pub updated_at_ms: i64,
}

/// Response of [`crate::routes::PERSONAL`] (`GET`): the bounded list of personal agents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalListResponse {
    /// The agents, oldest first.
    pub agents: Vec<PersonalAgentBody>,
}

/// Body of [`crate::routes::PERSONAL_CREATE`] (`POST`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalCreateRequest {
    /// Display name.
    pub name: String,
    /// Persona text, at most 4,000 characters.
    pub persona: String,
    /// Rules, one per line.
    pub rules: String,
    /// The initial brain.
    pub brain: BrainRefBody,
}

/// Body of [`crate::routes::PERSONAL`] (`PUT`): persona, rules and brain of an existing agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalUpdateRequest {
    /// The agent to change.
    pub id: String,
    /// New persona text.
    pub persona: String,
    /// New rules, one per line.
    pub rules: String,
    /// The brain the agent uses from now on. The timeline and memory are kept.
    pub brain: BrainRefBody,
}

/// One entry of a personal agent's timeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineEntryBody {
    /// Row identifier.
    pub id: String,
    /// The agent the entry belongs to.
    pub agent_id: String,
    /// Position in the timeline, starting at 1.
    pub seq: i64,
    /// Kind: `message`, `hand_off`, `summary` or `memory`.
    pub kind: String,
    /// Entry text.
    pub body: String,
    /// Creation time, Unix milliseconds.
    pub created_at_ms: i64,
}

/// Response of [`crate::routes::PERSONAL_TIMELINE`] (`GET`): one page of the timeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalTimelineResponse {
    /// Entries of this page, by `seq`.
    pub entries: Vec<TimelineEntryBody>,
    /// Cursor of the next page; `None` when exhausted.
    pub next_cursor: Option<i64>,
}

/// Where a personal agent hands its conversation. Only `conversation` exists (Q2); any other value fails to decode and
/// the server answers `400`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HandOffTarget {
    /// A new conversation session of the brain, in `cwd`.
    Conversation {
        /// Working directory of the new session; the server checks it against the project roots.
        cwd: String,
        /// Optional title, kept in the timeline entry.
        title: Option<String>,
    },
}

/// Body of [`crate::routes::PERSONAL_HANDOFF`] (`POST`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalHandOffRequest {
    /// The personal agent that hands off.
    pub agent_id: String,
    /// The hand-off target.
    pub target: HandOffTarget,
}

/// Response of [`crate::routes::PERSONAL_HANDOFF`] (`POST`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalHandOffResponse {
    /// Identifier of the new session of the brain.
    pub session_id: String,
    /// The `hand_off` timeline entry that names the session.
    pub entry: TimelineEntryBody,
}

/// Body of [`crate::routes::PERSONAL_COMPACT`] (`POST`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalCompactRequest {
    /// The personal agent whose timeline is compacted.
    pub agent_id: String,
}
