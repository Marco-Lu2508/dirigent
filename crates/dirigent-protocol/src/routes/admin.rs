//! Routes to agent-owned state, served by the agent's driver (`AgentDriver::agent_request`). Every body names
//! the agent and, where the agent has profiles, the profile. An agent that lacks the feature answers
//! `ErrorCode::Unsupported`.

/// Sessions of the agent's service (Prime roster). Body: [`crate::api::AdminRef`]. Response:
/// [`crate::api::RosterResponse`].
pub const ADMIN_ROSTER: &str = "/api/v1/admin/roster";
/// Sessions the agent saved and can resume. Body: [`crate::api::SavedSessionsRequest`]. Response:
/// [`dirigent_types::SavedSessionPage`].
pub const ADMIN_SAVED_SESSIONS: &str = "/api/v1/admin/saved-sessions";
/// Factory runs. Body: [`crate::api::FactoryRequest`]. Response: [`dirigent_types::FactoryOverview`].
pub const ADMIN_FACTORY: &str = "/api/v1/admin/factory";
/// Scheduled jobs (Prime heartbeats, Hermes cron jobs). Body: [`crate::api::AdminRef`]. Response:
/// [`crate::api::SchedulesResponse`].
pub const ADMIN_SCHEDULES: &str = "/api/v1/admin/schedules";
/// Create or change a scheduled job. Body: [`crate::api::ScheduleSaveRequest`]. Response:
/// [`dirigent_types::ScheduledJob`].
pub const ADMIN_SCHEDULE_SAVE: &str = "/api/v1/admin/schedules/save";
/// Pause, resume, run, stop or delete a scheduled job. Body: [`crate::api::ScheduleActionRequest`]. Response:
/// [`crate::api::Ack`].
pub const ADMIN_SCHEDULE_ACTION: &str = "/api/v1/admin/schedules/action";
/// Runs of a scheduled job. Body: [`crate::api::ScheduleRunsRequest`]. Response:
/// [`crate::api::ScheduleRunsResponse`].
pub const ADMIN_SCHEDULE_RUNS: &str = "/api/v1/admin/schedules/runs";
/// Profiles. Body: [`crate::api::AdminRef`] (`profile` ignored). Response: [`crate::api::ProfilesResponse`].
pub const ADMIN_PROFILES: &str = "/api/v1/admin/profiles";
/// Create or rename a profile. Body: [`crate::api::ProfileSaveRequest`]. Response:
/// [`dirigent_types::AgentProfile`].
pub const ADMIN_PROFILE_SAVE: &str = "/api/v1/admin/profiles/save";
/// Delete a profile. Body: [`crate::api::ProfileDeleteRequest`]. Response: [`crate::api::Ack`].
pub const ADMIN_PROFILE_DELETE: &str = "/api/v1/admin/profiles/delete";
/// Skills. Body: [`crate::api::AdminRef`]. Response: [`crate::api::SkillsResponse`].
pub const ADMIN_SKILLS: &str = "/api/v1/admin/skills";
/// One skill's document. Body: [`crate::api::SkillRef`]. Response: [`dirigent_types::SkillDocument`].
pub const ADMIN_SKILL: &str = "/api/v1/admin/skill";
/// Save a skill's document. Body: [`crate::api::SkillSaveRequest`]. Response: [`dirigent_types::SkillDocument`].
pub const ADMIN_SKILL_SAVE: &str = "/api/v1/admin/skill/save";
/// Enable or disable a skill. Body: [`crate::api::SkillToggleRequest`]. Response: [`crate::api::Ack`].
pub const ADMIN_SKILL_TOGGLE: &str = "/api/v1/admin/skill/toggle";
/// Memory entries and budgets. Body: [`crate::api::AdminRef`]. Response: [`dirigent_types::MemorySnapshot`].
pub const ADMIN_MEMORY: &str = "/api/v1/admin/memory";
/// Edit a memory entry; a stale id is `Conflict`. Body: [`crate::api::MemorySaveRequest`]. Response:
/// [`dirigent_types::MemorySnapshot`].
pub const ADMIN_MEMORY_SAVE: &str = "/api/v1/admin/memory/save";
/// Delete a memory entry. Body: [`crate::api::MemoryDeleteRequest`]. Response: [`dirigent_types::MemorySnapshot`].
pub const ADMIN_MEMORY_DELETE: &str = "/api/v1/admin/memory/delete";
/// Providers and models with sign-in state. Body: [`crate::api::AdminRef`]. Response:
/// [`dirigent_types::ModelCatalog`].
pub const ADMIN_MODELS: &str = "/api/v1/admin/models";
