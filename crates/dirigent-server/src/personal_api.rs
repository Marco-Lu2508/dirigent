//! Personal agent routes (P3, CS15): list, create, read, timeline and the hand-off. Thin wrappers over
//! `dirigent_sched::personal`. The hand-off accepts only the `conversation` target (Q2); any other body is a 400.
//! The store is synchronous SQLite, so each call runs on the blocking pool.

use std::path::PathBuf;

use axum::extract::{Extension, Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use dirigent_protocol::api::HandOffTarget;
use dirigent_protocol::api::{
    BrainRefBody, ErrorCode, PersonalAgentBody, PersonalCompactRequest, PersonalCreateRequest,
    PersonalHandOffRequest, PersonalHandOffResponse, PersonalListResponse, PersonalTimelineResponse,
    PersonalUpdateRequest, TimelineEntryBody,
};
use dirigent_protocol::routes;
use dirigent_sched::SchedError;
use dirigent_sched::personal::handoff::{HandOff, hand_off};
use dirigent_sched::personal::{
    BrainRef, NewPersonalAgent, PersonalAgent, PersonalStore, TimelineEntry, compact_entry,
};
use dirigent_store::AuthSession;
use dirigent_types::AgentId;
use serde::Deserialize;

use crate::app::AppState;
use crate::error::HttpError;
use crate::schedules_api::{check_csrf, resolve_cwd, sched_error};

/// Page size of `GET personal` when the request gives no limit.
const AGENTS_DEFAULT: usize = 50;
/// Page size of `GET personal/timeline` when the request gives no limit.
const TIMELINE_DEFAULT: usize = 50;
/// Largest page of `GET personal/timeline`.
const TIMELINE_MAX: usize = 200;

/// The database path and the data root the personal store opens with.
fn store_paths(state: &AppState) -> (PathBuf, PathBuf) {
    (state.config.database_path(), state.config.data_dir.clone())
}

/// Runs a synchronous personal-store call on the blocking pool and maps its error.
async fn blocking<T, F>(work: F) -> Result<T, HttpError>
where
    F: FnOnce() -> Result<T, SchedError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(work).await.map_err(|_| HttpError::internal())?.map_err(sched_error)
}

/// Maps a stored personal agent to its client body.
fn agent_body(agent: PersonalAgent) -> PersonalAgentBody {
    PersonalAgentBody {
        id: agent.id,
        name: agent.name,
        persona: agent.persona,
        rules: agent.rules,
        brain: BrainRefBody { agent_id: agent.brain.agent_id, profile: agent.brain.profile },
        created_at_ms: agent.created_at,
        updated_at_ms: agent.updated_at,
    }
}

/// Maps a timeline entry to its client body.
fn entry_body(entry: TimelineEntry) -> TimelineEntryBody {
    TimelineEntryBody {
        id: entry.id,
        agent_id: entry.agent_id,
        seq: entry.seq,
        kind: entry.kind,
        body: entry.body,
        created_at_ms: entry.created_at,
    }
}

/// Query of `GET personal`.
#[derive(Debug, Deserialize)]
struct ListQuery {
    /// Most agents to return, 1 to 100.
    limit: Option<usize>,
}

/// `GET personal`: a bounded list of personal agents, oldest first.
async fn list(
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> Result<Json<PersonalListResponse>, HttpError> {
    let (db, data) = store_paths(&state);
    let limit = query.limit.unwrap_or(AGENTS_DEFAULT);
    let agents = blocking(move || PersonalStore::open(&db, &data)?.list_agents(limit)).await?;
    Ok(Json(PersonalListResponse { agents: agents.into_iter().map(agent_body).collect() }))
}

/// `POST personal/create`: creates a personal agent with a generated id.
async fn create(
    State(state): State<AppState>,
    Json(req): Json<PersonalCreateRequest>,
) -> Result<Json<PersonalAgentBody>, HttpError> {
    let new = NewPersonalAgent {
        name: req.name,
        persona: req.persona,
        rules: req.rules,
        brain: BrainRef { agent_id: req.brain.agent_id, profile: req.brain.profile },
    };
    let (db, data) = store_paths(&state);
    let agent = blocking(move || PersonalStore::open(&db, &data)?.create_agent(&new)).await?;
    Ok(Json(agent_body(agent)))
}

/// `GET personal/{id}`.
async fn get_one(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PersonalAgentBody>, HttpError> {
    let (db, data) = store_paths(&state);
    let agent = blocking(move || PersonalStore::open(&db, &data)?.get_agent(&id)).await?;
    Ok(Json(agent_body(agent)))
}

/// Query of `GET personal/timeline`.
#[derive(Debug, Deserialize)]
struct TimelineQuery {
    /// The personal agent whose timeline is read. Required.
    agent: Option<String>,
    /// The `seq` after which the page starts.
    cursor: Option<i64>,
    /// Page size, 1 to 200.
    limit: Option<usize>,
}

/// `GET personal/timeline`: one page of a personal agent's timeline, oldest first.
async fn timeline(
    State(state): State<AppState>,
    Query(query): Query<TimelineQuery>,
) -> Result<Json<PersonalTimelineResponse>, HttpError> {
    let agent = query
        .agent
        .ok_or_else(|| HttpError::new(ErrorCode::BadRequest, "query parameter agent is required"))?;
    let limit = query.limit.unwrap_or(TIMELINE_DEFAULT);
    if limit == 0 || limit > TIMELINE_MAX {
        return Err(HttpError::new(ErrorCode::BadRequest, format!("limit must be 1 to {TIMELINE_MAX}")));
    }
    let after = query.cursor.unwrap_or(0);
    let (db, data) = store_paths(&state);
    let entries = blocking(move || PersonalStore::open(&db, &data)?.timeline(&agent)).await?;
    let mut page: Vec<TimelineEntry> =
        entries.into_iter().filter(|e| e.seq > after).take(limit + 1).collect();
    let next_cursor = if page.len() > limit {
        page.truncate(limit);
        page.last().map(|e| e.seq)
    } else {
        None
    };
    Ok(Json(PersonalTimelineResponse { entries: page.into_iter().map(entry_body).collect(), next_cursor }))
}

/// `POST personal/handoff`: starts a new conversation session of the agent's brain in a checked working directory.
/// The body is decoded by hand so that any malformed body, including one naming another target, is a typed 400
/// rather than axum's 422.
async fn hand_off_route(
    State(state): State<AppState>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<PersonalHandOffResponse>, HttpError> {
    let req: PersonalHandOffRequest = serde_json::from_value(body).map_err(|_| {
        HttpError::new(ErrorCode::BadRequest, "hand-off needs an agent id and a conversation target")
    })?;
    let HandOffTarget::Conversation { cwd, title } = req.target;
    let cwd = resolve_cwd(&state, &cwd)?;
    let (db, data) = store_paths(&state);
    let agent_id = req.agent_id;
    let (store, agent) = blocking(move || {
        let store = PersonalStore::open(&db, &data)?;
        let agent = store.get_agent(&agent_id)?;
        Ok((store, agent))
    })
    .await?;
    let driver = state
        .sessions
        .driver(&AgentId::new(agent.brain.agent_id.clone()))
        .ok_or_else(|| HttpError::new(ErrorCode::AgentUnavailable, "the brain agent is not available"))?;
    let report = hand_off(&store, driver.as_ref(), &agent, HandOff::Conversation { cwd, title })
        .await
        .map_err(sched_error)?;
    Ok(Json(PersonalHandOffResponse { session_id: report.session_id, entry: entry_body(report.entry) }))
}

/// `PUT personal`: changes the persona, the rules and the brain of an agent. The timeline and memory are kept. The
/// route is not `POST`, so the CSRF header is checked here.
async fn update(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Json(req): Json<PersonalUpdateRequest>,
) -> Result<Json<PersonalAgentBody>, HttpError> {
    check_csrf(&headers, &auth)?;
    let brain = BrainRef { agent_id: req.brain.agent_id, profile: req.brain.profile };
    let (db, data) = store_paths(&state);
    let agent = blocking(move || {
        PersonalStore::open(&db, &data)?.update_agent(&req.id, &req.persona, &req.rules, &brain)
    })
    .await?;
    Ok(Json(agent_body(agent)))
}

/// `POST personal/compact`: compacts the timeline of an agent. The brain writes a summary, which is stored as a memory
/// file and named by a `summary` timeline entry. The brain's driver must be available.
async fn compact_route(
    State(state): State<AppState>,
    Json(req): Json<PersonalCompactRequest>,
) -> Result<Json<TimelineEntryBody>, HttpError> {
    let (db, data) = store_paths(&state);
    let agent_id = req.agent_id;
    let agent = blocking(move || PersonalStore::open(&db, &data)?.get_agent(&agent_id)).await?;
    let driver = state
        .sessions
        .driver(&AgentId::new(agent.brain.agent_id.clone()))
        .ok_or_else(|| HttpError::new(ErrorCode::AgentUnavailable, "the brain agent is not available"))?;
    let (db, data) = store_paths(&state);
    let store = blocking(move || PersonalStore::open(&db, &data)).await?;
    let (_, entry) = compact_entry(&store, driver.as_ref(), &agent).await.map_err(sched_error)?;
    Ok(Json(entry_body(entry)))
}

/// The personal agent routes.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::PERSONAL, get(list).put(update))
        .route(routes::PERSONAL_CREATE, post(create))
        .route(routes::PERSONAL_AGENT, get(get_one))
        .route(routes::PERSONAL_COMPACT, post(compact_route))
        .route(routes::PERSONAL_HANDOFF, post(hand_off_route))
        .route(routes::PERSONAL_TIMELINE, get(timeline))
}
