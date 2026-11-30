//! Bodies of the `admin/*` routes: agent-owned state served by the agent's driver.

use dirigent_types::{
    AgentId, AgentProfile, RosterEntry, ScheduleAction, ScheduleDraft, ScheduleRun, ScheduledJob,
    SkillSummary,
};
use serde::{Deserialize, Serialize};

/// Names an agent and, for agents with profiles, the profile (`None`: the default profile).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminRef {
    /// The agent.
    pub agent_id: AgentId,
    /// The profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

/// Response of [`crate::routes::ADMIN_ROSTER`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterResponse {
    /// Every session of the agent's service.
    pub entries: Vec<RosterEntry>,
}

/// Body of [`crate::routes::ADMIN_SAVED_SESSIONS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSessionsRequest {
    /// The agent.
    pub agent_id: AgentId,
    /// Only sessions of this working directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// `next_cursor` of the previous page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

/// Body of [`crate::routes::ADMIN_FACTORY`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactoryRequest {
    /// The agent.
    pub agent_id: AgentId,
    /// The roster entry whose factory to read.
    pub handle: String,
}

/// Response of [`crate::routes::ADMIN_SCHEDULES`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedulesResponse {
    /// Scheduled jobs.
    pub jobs: Vec<ScheduledJob>,
}

/// Body of [`crate::routes::ADMIN_SCHEDULE_SAVE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleSaveRequest {
    /// The agent.
    pub agent_id: AgentId,
    /// The profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The job.
    pub job: ScheduleDraft,
}

/// Body of [`crate::routes::ADMIN_SCHEDULE_ACTION`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleActionRequest {
    /// The agent.
    pub agent_id: AgentId,
    /// The profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The job.
    pub job_id: String,
    /// `ScheduledJob::owner` of the job, for agents that need it (Prime heartbeats).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// What to do.
    pub action: ScheduleAction,
}

/// Body of [`crate::routes::ADMIN_SCHEDULE_RUNS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleRunsRequest {
    /// The agent.
    pub agent_id: AgentId,
    /// The profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The job.
    pub job_id: String,
}

/// Response of [`crate::routes::ADMIN_SCHEDULE_RUNS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleRunsResponse {
    /// Runs, newest first.
    pub runs: Vec<ScheduleRun>,
}

/// Response of [`crate::routes::ADMIN_PROFILES`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfilesResponse {
    /// Profiles; the picker of the new-session form lists them.
    pub profiles: Vec<AgentProfile>,
}

/// Body of [`crate::routes::ADMIN_PROFILE_SAVE`]: creates `name`, or renames `previous_name` to `name`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileSaveRequest {
    /// The agent.
    pub agent_id: AgentId,
    /// The profile's (new) name.
    pub name: String,
    /// The profile to rename; `None` creates one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_name: Option<String>,
    /// Description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Body of [`crate::routes::ADMIN_PROFILE_DELETE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileDeleteRequest {
    /// The agent.
    pub agent_id: AgentId,
    /// The profile.
    pub name: String,
}

/// Response of [`crate::routes::ADMIN_SKILLS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillsResponse {
    /// Skills.
    pub skills: Vec<SkillSummary>,
}

/// Body of [`crate::routes::ADMIN_SKILL`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillRef {
    /// The agent.
    pub agent_id: AgentId,
    /// The profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The skill.
    pub skill_id: String,
}

/// Body of [`crate::routes::ADMIN_SKILL_SAVE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillSaveRequest {
    /// The agent.
    pub agent_id: AgentId,
    /// The profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The skill.
    pub skill_id: String,
    /// New Markdown source.
    pub content: String,
}

/// Body of [`crate::routes::ADMIN_SKILL_TOGGLE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillToggleRequest {
    /// The agent.
    pub agent_id: AgentId,
    /// The profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The skill.
    pub skill_id: String,
    /// Use it.
    pub enabled: bool,
}

/// Body of [`crate::routes::ADMIN_MEMORY_SAVE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemorySaveRequest {
    /// The agent.
    pub agent_id: AgentId,
    /// The profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The entry.
    pub entry_id: String,
    /// New text.
    pub text: String,
}

/// Body of [`crate::routes::ADMIN_MEMORY_DELETE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryDeleteRequest {
    /// The agent.
    pub agent_id: AgentId,
    /// The profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The entry.
    pub entry_id: String,
}
