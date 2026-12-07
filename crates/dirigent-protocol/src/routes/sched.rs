//! Automation, schedule, personal agent and hand-off routes (P3, `CS15a`). Reads are `GET`; writes are `POST`, `PUT` or
//! `DELETE` and check the CSRF header like the other write routes. Bodies are in [`crate::api`]. Query parameters
//! (`cursor`, `limit`, `expr`, `zone`, `count`, `agent`) are read from the URL, not from a body.

/// `GET` lists automations (query `cursor`, `limit`). `POST` creates an automation, or updates one when the body
/// carries an `id`. Body of `POST`: [`dirigent_types::AutomationDraft`]. Response: [`crate::api::AutomationListResponse`]
/// for `GET`, [`dirigent_types::Automation`] for `POST`.
pub const AUTOMATIONS: &str = "/api/v1/automations";
/// `GET` reads one automation. `DELETE` removes it and its run rows (204, or 404 for an unknown id). Response of
/// `GET`: [`dirigent_types::Automation`].
pub const AUTOMATION: &str = "/api/v1/automations/{id}";
/// Pauses an automation. `POST`, body `{}`. Response: [`dirigent_types::Automation`].
pub const AUTOMATION_PAUSE: &str = "/api/v1/automations/{id}/pause";
/// Resumes an automation and computes its next fire from now. `POST`, body `{}`. Response: [`dirigent_types::Automation`].
pub const AUTOMATION_RESUME: &str = "/api/v1/automations/{id}/resume";
/// Runs an automation once now, enabled or not. `POST`, body `{}`. Response: [`crate::api::AutomationRunResponse`].
pub const AUTOMATION_RUN: &str = "/api/v1/automations/{id}/run";
/// Run history of one automation, newest first (query `cursor`, `limit`). `GET`. Response:
/// [`crate::api::AutomationRunsResponse`].
pub const AUTOMATION_RUNS: &str = "/api/v1/automations/{id}/runs";
/// Next instants of a cron expression (query `expr`, `zone`, `count` up to 10). `GET`. Response:
/// [`crate::api::AutomationPreviewResponse`].
pub const AUTOMATION_PREVIEW: &str = "/api/v1/automations/preview";
/// The merged schedule list of automations, Hermes cron jobs and Prime heartbeats. `GET`. Response:
/// [`crate::api::ScheduleListResponse`].
pub const SCHEDULES: &str = "/api/v1/schedules";
/// `GET` lists personal agents (bounded). `PUT` changes persona, rules and brain of one agent. Body of `PUT`:
/// [`crate::api::PersonalUpdateRequest`]; response [`crate::api::PersonalAgentBody`].
pub const PERSONAL: &str = "/api/v1/personal";
/// Creates a personal agent. `POST`, body [`crate::api::PersonalCreateRequest`]. Response:
/// [`crate::api::PersonalAgentBody`].
pub const PERSONAL_CREATE: &str = "/api/v1/personal/create";
/// Reads one personal agent. `GET`. Response: [`crate::api::PersonalAgentBody`].
pub const PERSONAL_AGENT: &str = "/api/v1/personal/{id}";
/// Hands a personal conversation to a new brain session. Only the `conversation` target exists (Q2); any other
/// target is `400`. `POST`, body [`crate::api::PersonalHandOffRequest`]. Response: [`crate::api::PersonalHandOffResponse`].
pub const PERSONAL_HANDOFF: &str = "/api/v1/personal/handoff";
/// Compacts the timeline of a personal agent. `POST`, body [`crate::api::PersonalCompactRequest`]. Response:
/// [`crate::api::TimelineEntryBody`] of the summary entry.
pub const PERSONAL_COMPACT: &str = "/api/v1/personal/compact";
/// Timeline of a personal agent, oldest first (query `agent`, `cursor`). `GET`. Response:
/// [`crate::api::PersonalTimelineResponse`].
pub const PERSONAL_TIMELINE: &str = "/api/v1/personal/timeline";
