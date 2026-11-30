//! Requests about agent-owned state, served by [`crate::AgentDriver::agent_request`].

use dirigent_types::{
    AgentProfile, FactoryOverview, MemorySnapshot, ModelCatalog, RosterEntry, SavedSessionPage,
    ScheduleAction, ScheduleDraft, ScheduleRun, ScheduledJob, SkillDocument, SkillSummary,
};

/// A request about state the agent owns: its service's sessions, schedules, profiles, skills, memory and
/// models. One variant per `/api/v1/admin/*` route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentRequest {
    /// Sessions of the agent's service.
    Roster,
    /// Sessions the agent saved, optionally for one working directory.
    SavedSessions {
        /// Working directory.
        cwd: Option<String>,
        /// Cursor of the page.
        cursor: Option<String>,
    },
    /// Factory runs of a roster entry.
    Factory {
        /// The roster entry.
        handle: String,
    },
    /// Scheduled jobs.
    Schedules,
    /// Create or change a scheduled job.
    SaveSchedule(ScheduleDraft),
    /// Act on a scheduled job.
    ScheduleAction {
        /// The job.
        job_id: String,
        /// Its owner, where the agent needs one.
        owner: Option<String>,
        /// What to do.
        action: ScheduleAction,
    },
    /// Runs of a scheduled job.
    ScheduleRuns {
        /// The job.
        job_id: String,
    },
    /// Profiles.
    Profiles,
    /// Create a profile, or rename `previous_name` to `name`.
    SaveProfile {
        /// New name.
        name: String,
        /// The profile to rename.
        previous_name: Option<String>,
        /// Description.
        description: Option<String>,
    },
    /// Delete a profile.
    DeleteProfile {
        /// The profile.
        name: String,
    },
    /// Skills.
    Skills,
    /// One skill's document.
    Skill {
        /// The skill.
        skill_id: String,
    },
    /// Save a skill's document.
    SaveSkill {
        /// The skill.
        skill_id: String,
        /// New Markdown source.
        content: String,
    },
    /// Enable or disable a skill.
    ToggleSkill {
        /// The skill.
        skill_id: String,
        /// Use it.
        enabled: bool,
    },
    /// Memory entries.
    Memory,
    /// Edit a memory entry.
    SaveMemory {
        /// The entry.
        entry_id: String,
        /// New text.
        text: String,
    },
    /// Delete a memory entry.
    DeleteMemory {
        /// The entry.
        entry_id: String,
    },
    /// Providers and models.
    Models,
}

impl AgentRequest {
    /// The feature in words, for `Unsupported` messages ("this agent does not support {feature}").
    #[must_use]
    pub fn feature_name(&self) -> &'static str {
        match self {
            Self::Roster => "a session roster",
            Self::SavedSessions { .. } => "saved sessions",
            Self::Factory { .. } => "factory runs",
            Self::Schedules
            | Self::SaveSchedule(_)
            | Self::ScheduleAction { .. }
            | Self::ScheduleRuns { .. } => "scheduled jobs",
            Self::Profiles | Self::SaveProfile { .. } | Self::DeleteProfile { .. } => "profiles",
            Self::Skills | Self::Skill { .. } | Self::SaveSkill { .. } | Self::ToggleSkill { .. } => "skills",
            Self::Memory | Self::SaveMemory { .. } | Self::DeleteMemory { .. } => "memory",
            Self::Models => "a model catalog",
        }
    }
}

/// The answer to an [`AgentRequest`]; the server checks that the variant fits the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentResponse {
    /// Done, nothing to return.
    Done,
    /// The roster.
    Roster(Vec<RosterEntry>),
    /// A page of saved sessions.
    SavedSessions(SavedSessionPage),
    /// Factory runs.
    Factory(FactoryOverview),
    /// Scheduled jobs.
    Schedules(Vec<ScheduledJob>),
    /// One scheduled job.
    Schedule(ScheduledJob),
    /// Runs of a job.
    ScheduleRuns(Vec<ScheduleRun>),
    /// Profiles.
    Profiles(Vec<AgentProfile>),
    /// One profile.
    Profile(AgentProfile),
    /// Skills.
    Skills(Vec<SkillSummary>),
    /// One skill's document.
    Skill(SkillDocument),
    /// Memory.
    Memory(MemorySnapshot),
    /// Providers and models.
    Models(ModelCatalog),
}
