//! `admin/*` routes: agent-owned state (roster, saved sessions, factory, schedules, profiles, skills, memory,
//! models) served by the agent's driver through `AgentDriver::agent_request`. The server only dispatches by
//! `agent_id`; a driver that lacks a feature answers `Unsupported` (422) and the UI hides the page.

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use dirigent_drivers::{AgentRequest, AgentResponse};
use dirigent_protocol::api::{
    Ack, AdminRef, ErrorCode, FactoryRequest, MemoryDeleteRequest, MemorySaveRequest, ProfileDeleteRequest,
    ProfileSaveRequest, ProfilesResponse, RosterResponse, SavedSessionsRequest, ScheduleActionRequest,
    ScheduleRunsRequest, ScheduleRunsResponse, ScheduleSaveRequest, SchedulesResponse, SkillRef,
    SkillSaveRequest, SkillToggleRequest, SkillsResponse,
};
use dirigent_protocol::routes;
use dirigent_types::{
    AgentId, AgentProfile, FactoryOverview, MemorySnapshot, ModelCatalog, SavedSessionPage, ScheduledJob,
    SkillDocument,
};

use crate::app::AppState;
use crate::error::HttpError;
use crate::passthrough::contract_error;

type Reply<T> = Result<Json<T>, HttpError>;

/// Passes `request` to the agent's driver and returns its answer.
async fn call(
    state: &AppState,
    agent_id: &AgentId,
    profile: Option<String>,
    request: AgentRequest,
) -> Result<AgentResponse, HttpError> {
    let driver = state
        .sessions
        .driver(agent_id)
        .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "agent not found"))?;
    driver.agent_request(profile, request).await.map_err(|err| contract_error(&err))
}

/// The error for a driver that answered with a payload that does not fit the request.
fn mismatch() -> HttpError {
    tracing::error!("a driver answered an admin request with the wrong payload");
    HttpError::internal()
}

/// Unwraps one payload variant of an [`AgentResponse`] with `pick`.
fn expect<T>(response: AgentResponse, pick: impl FnOnce(AgentResponse) -> Option<T>) -> Reply<T> {
    pick(response).map(Json).ok_or_else(mismatch)
}

fn done(response: &AgentResponse) -> Reply<Ack> {
    if matches!(response, AgentResponse::Done) { Ok(Json(Ack::OK)) } else { Err(mismatch()) }
}

async fn roster(State(s): State<AppState>, Json(r): Json<AdminRef>) -> Reply<RosterResponse> {
    let res = call(&s, &r.agent_id, r.profile, AgentRequest::Roster).await?;
    expect(
        res,
        |v| if let AgentResponse::Roster(entries) = v { Some(RosterResponse { entries }) } else { None },
    )
}

async fn saved_sessions(
    State(s): State<AppState>,
    Json(r): Json<SavedSessionsRequest>,
) -> Reply<SavedSessionPage> {
    let res =
        call(&s, &r.agent_id, None, AgentRequest::SavedSessions { cwd: r.cwd, cursor: r.cursor }).await?;
    expect(res, |v| if let AgentResponse::SavedSessions(p) = v { Some(p) } else { None })
}

async fn factory(State(s): State<AppState>, Json(r): Json<FactoryRequest>) -> Reply<FactoryOverview> {
    let res = call(&s, &r.agent_id, None, AgentRequest::Factory { handle: r.handle }).await?;
    expect(res, |v| if let AgentResponse::Factory(f) = v { Some(f) } else { None })
}

async fn schedules(State(s): State<AppState>, Json(r): Json<AdminRef>) -> Reply<SchedulesResponse> {
    let res = call(&s, &r.agent_id, r.profile, AgentRequest::Schedules).await?;
    expect(
        res,
        |v| if let AgentResponse::Schedules(jobs) = v { Some(SchedulesResponse { jobs }) } else { None },
    )
}

async fn schedule_save(State(s): State<AppState>, Json(r): Json<ScheduleSaveRequest>) -> Reply<ScheduledJob> {
    let res = call(&s, &r.agent_id, r.profile, AgentRequest::SaveSchedule(r.job)).await?;
    expect(res, |v| if let AgentResponse::Schedule(j) = v { Some(j) } else { None })
}

async fn schedule_action(State(s): State<AppState>, Json(r): Json<ScheduleActionRequest>) -> Reply<Ack> {
    let request = AgentRequest::ScheduleAction { job_id: r.job_id, owner: r.owner, action: r.action };
    done(&call(&s, &r.agent_id, r.profile, request).await?)
}

async fn schedule_runs(
    State(s): State<AppState>,
    Json(r): Json<ScheduleRunsRequest>,
) -> Reply<ScheduleRunsResponse> {
    let res = call(&s, &r.agent_id, r.profile, AgentRequest::ScheduleRuns { job_id: r.job_id }).await?;
    expect(res, |v| {
        if let AgentResponse::ScheduleRuns(runs) = v { Some(ScheduleRunsResponse { runs }) } else { None }
    })
}

async fn profiles(State(s): State<AppState>, Json(r): Json<AdminRef>) -> Reply<ProfilesResponse> {
    let res = call(&s, &r.agent_id, r.profile, AgentRequest::Profiles).await?;
    expect(res, |v| {
        if let AgentResponse::Profiles(profiles) = v { Some(ProfilesResponse { profiles }) } else { None }
    })
}

async fn profile_save(State(s): State<AppState>, Json(r): Json<ProfileSaveRequest>) -> Reply<AgentProfile> {
    let request = AgentRequest::SaveProfile {
        name: r.name,
        previous_name: r.previous_name,
        description: r.description,
    };
    let res = call(&s, &r.agent_id, None, request).await?;
    expect(res, |v| if let AgentResponse::Profile(p) = v { Some(p) } else { None })
}

async fn profile_delete(State(s): State<AppState>, Json(r): Json<ProfileDeleteRequest>) -> Reply<Ack> {
    done(&call(&s, &r.agent_id, None, AgentRequest::DeleteProfile { name: r.name }).await?)
}

async fn skills(State(s): State<AppState>, Json(r): Json<AdminRef>) -> Reply<SkillsResponse> {
    let res = call(&s, &r.agent_id, r.profile, AgentRequest::Skills).await?;
    expect(
        res,
        |v| if let AgentResponse::Skills(skills) = v { Some(SkillsResponse { skills }) } else { None },
    )
}

fn skill_doc(response: AgentResponse) -> Reply<SkillDocument> {
    expect(response, |v| if let AgentResponse::Skill(d) = v { Some(d) } else { None })
}

async fn skill(State(s): State<AppState>, Json(r): Json<SkillRef>) -> Reply<SkillDocument> {
    skill_doc(call(&s, &r.agent_id, r.profile, AgentRequest::Skill { skill_id: r.skill_id }).await?)
}

async fn skill_save(State(s): State<AppState>, Json(r): Json<SkillSaveRequest>) -> Reply<SkillDocument> {
    let request = AgentRequest::SaveSkill { skill_id: r.skill_id, content: r.content };
    skill_doc(call(&s, &r.agent_id, r.profile, request).await?)
}

async fn skill_toggle(State(s): State<AppState>, Json(r): Json<SkillToggleRequest>) -> Reply<Ack> {
    let request = AgentRequest::ToggleSkill { skill_id: r.skill_id, enabled: r.enabled };
    done(&call(&s, &r.agent_id, r.profile, request).await?)
}

fn memory_of(response: AgentResponse) -> Reply<MemorySnapshot> {
    expect(response, |v| if let AgentResponse::Memory(m) = v { Some(m) } else { None })
}

async fn memory(State(s): State<AppState>, Json(r): Json<AdminRef>) -> Reply<MemorySnapshot> {
    memory_of(call(&s, &r.agent_id, r.profile, AgentRequest::Memory).await?)
}

async fn memory_save(State(s): State<AppState>, Json(r): Json<MemorySaveRequest>) -> Reply<MemorySnapshot> {
    let request = AgentRequest::SaveMemory { entry_id: r.entry_id, text: r.text };
    memory_of(call(&s, &r.agent_id, r.profile, request).await?)
}

async fn memory_delete(
    State(s): State<AppState>,
    Json(r): Json<MemoryDeleteRequest>,
) -> Reply<MemorySnapshot> {
    memory_of(call(&s, &r.agent_id, r.profile, AgentRequest::DeleteMemory { entry_id: r.entry_id }).await?)
}

async fn models(State(s): State<AppState>, Json(r): Json<AdminRef>) -> Reply<ModelCatalog> {
    let res = call(&s, &r.agent_id, r.profile, AgentRequest::Models).await?;
    expect(res, |v| if let AgentResponse::Models(m) = v { Some(m) } else { None })
}

/// The `admin/*` routes.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::ADMIN_ROSTER, post(roster))
        .route(routes::ADMIN_SAVED_SESSIONS, post(saved_sessions))
        .route(routes::ADMIN_FACTORY, post(factory))
        .route(routes::ADMIN_SCHEDULES, post(schedules))
        .route(routes::ADMIN_SCHEDULE_SAVE, post(schedule_save))
        .route(routes::ADMIN_SCHEDULE_ACTION, post(schedule_action))
        .route(routes::ADMIN_SCHEDULE_RUNS, post(schedule_runs))
        .route(routes::ADMIN_PROFILES, post(profiles))
        .route(routes::ADMIN_PROFILE_SAVE, post(profile_save))
        .route(routes::ADMIN_PROFILE_DELETE, post(profile_delete))
        .route(routes::ADMIN_SKILLS, post(skills))
        .route(routes::ADMIN_SKILL, post(skill))
        .route(routes::ADMIN_SKILL_SAVE, post(skill_save))
        .route(routes::ADMIN_SKILL_TOGGLE, post(skill_toggle))
        .route(routes::ADMIN_MEMORY, post(memory))
        .route(routes::ADMIN_MEMORY_SAVE, post(memory_save))
        .route(routes::ADMIN_MEMORY_DELETE, post(memory_delete))
        .route(routes::ADMIN_MODELS, post(models))
}
