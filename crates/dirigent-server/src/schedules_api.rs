//! Automation, schedule and cron-preview routes (P3, CS15). Thin wrappers over `dirigent-sched`: parse the request,
//! resolve the working directory against the project roots, call the `Scheduler`, map `SchedError` to `HttpError`.
//! Every route sits behind `guard::require_session`, which checks the pairing, the Origin and the CSRF header on POST.
//! `DELETE` is not POST, so it checks the CSRF header here.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use dirigent_drivers::AgentDriver;
use dirigent_protocol::CSRF_HEADER;
use dirigent_protocol::api::{
    AutomationListResponse, AutomationPreviewResponse, AutomationRun, AutomationRunResponse,
    AutomationRunsResponse, ErrorCode, ScheduleListResponse, ScheduleSourceError,
};
use dirigent_protocol::routes;
use dirigent_sched::SchedError;
use dirigent_sched::crud::LIST_MAX;
use dirigent_sched::heartbeat::{ReadSource, SourceError, SourceRead, merged_rows, read_sources};
use dirigent_sched::scheduler::{Scheduler, SystemWallClock, WallClock};
use dirigent_store::AuthSession;
use dirigent_types::{AgentProtocol, AgentRef, Automation, AutomationDraft, ScheduleSource};
use serde::Deserialize;

use crate::app::AppState;
use crate::auth::constant_time_eq;
use crate::config::ServerConfig;
use crate::error::HttpError;

/// Page size of `GET automations` when the request gives no limit.
const LIST_DEFAULT: usize = 50;
/// Instants returned by `GET automations/preview` when the request gives no count.
const PREVIEW_DEFAULT: usize = 5;
/// How long a run may hold its lease before it counts as interrupted.
const LEASE: Duration = Duration::from_mins(15);

/// Opens the scheduler on the server's database. It is returned stopped: the binary starts it after the listener is
/// bound, and stops it, awaited, at shutdown.
pub(crate) fn open_scheduler(
    config: &ServerConfig,
    agents: Vec<Arc<dyn AgentDriver>>,
    clock: Option<Arc<dyn WallClock>>,
) -> Option<Arc<Scheduler>> {
    let owner = format!("dirigent-{}", std::process::id());
    let clock = clock.unwrap_or_else(|| Arc::new(SystemWallClock));
    match Scheduler::new(&config.database_path(), clock, agents, owner, LEASE) {
        Ok(scheduler) => Some(Arc::new(scheduler)),
        Err(err) => {
            tracing::error!(error = %err, "scheduler could not open; automations are disabled");
            None
        }
    }
}

/// Maps a scheduler error to the HTTP error type. Messages are the scheduler's own fixed texts or user input; store,
/// driver and path text never reaches a response.
pub(crate) fn sched_error(err: SchedError) -> HttpError {
    match err {
        SchedError::InvalidCron(message)
        | SchedError::InvalidZone(message)
        | SchedError::InvalidAutomation(message)
        | SchedError::InvalidPersonal(message) => HttpError::new(ErrorCode::BadRequest, message),
        SchedError::Conflict(message) => HttpError::new(ErrorCode::Conflict, message),
        SchedError::NotFound(_) => HttpError::new(ErrorCode::NotFound, "not found"),
        SchedError::UnsafePath(_) | SchedError::UnsafeEndpoint(_) => {
            HttpError::new(ErrorCode::BadRequest, "path or endpoint is not allowed")
        }
        SchedError::Driver(err) => {
            tracing::error!(error = %err, "agent failed");
            HttpError::new(ErrorCode::AgentUnavailable, "the agent could not start")
        }
        other => {
            tracing::error!(error = %other, "scheduler operation failed");
            HttpError::internal()
        }
    }
}

/// The scheduler of the state, or an internal error when it did not open at start-up.
fn scheduler(state: &AppState) -> Result<Arc<Scheduler>, HttpError> {
    state.sched.clone().ok_or_else(|| HttpError::new(ErrorCode::Internal, "scheduler is not available"))
}

/// CSRF check for a mutating route the guard does not cover (`DELETE`, `PUT`). Compared in constant time.
pub(crate) fn check_csrf(headers: &HeaderMap, auth: &AuthSession) -> Result<(), HttpError> {
    let supplied = headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if !supplied.is_empty() && constant_time_eq(supplied, &auth.csrf_token) {
        Ok(())
    } else {
        Err(HttpError::new(ErrorCode::Forbidden, "missing or invalid CSRF token"))
    }
}

/// Resolves a working directory: symlinks are followed and the result must lie under a configured project root, using
/// the guard of `projects`. With no root configured nothing is allowed, because automations run only in project
/// folders.
///
/// # Errors
///
/// `BadRequest` when the path is relative, missing, not a directory, or outside every root.
pub(crate) fn resolve_cwd(state: &AppState, cwd: &str) -> Result<String, HttpError> {
    let roots = state.settings.get().general.project_roots.clone();
    if roots.is_empty() {
        return Err(HttpError::new(ErrorCode::BadRequest, "no project root is configured"));
    }
    crate::projects::resolve_folder(cwd, &roots).map(|folder| folder.path)
}

/// Query of `GET automations`.
#[derive(Debug, Deserialize)]
struct ListQuery {
    /// Id after which the page starts.
    cursor: Option<String>,
    /// Page size; the scheduler checks the range.
    limit: Option<usize>,
}

/// `GET automations`: one bounded page of automations, in id order.
async fn list(
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> Result<Json<AutomationListResponse>, HttpError> {
    let page = scheduler(&state)?
        .list(query.cursor, query.limit.unwrap_or(LIST_DEFAULT))
        .await
        .map_err(sched_error)?;
    Ok(Json(AutomationListResponse { items: page.items, next_cursor: page.next_cursor }))
}

/// `POST automations`: creates an automation, or updates one when the body carries an id. The working directory is
/// resolved first and the stored path is the resolved one.
async fn save(
    State(state): State<AppState>,
    Json(mut draft): Json<AutomationDraft>,
) -> Result<Json<Automation>, HttpError> {
    draft.cwd = resolve_cwd(&state, &draft.cwd)?;
    let sched = scheduler(&state)?;
    let saved = if draft.id.is_some() { sched.update(draft).await } else { sched.create(draft).await };
    Ok(Json(saved.map_err(sched_error)?))
}

/// `GET automations/{id}`.
async fn get_one(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Automation>, HttpError> {
    Ok(Json(scheduler(&state)?.get(&id).await.map_err(sched_error)?))
}

/// `DELETE automations/{id}`: removes the automation and its run rows.
async fn remove(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<StatusCode, HttpError> {
    check_csrf(&headers, &auth)?;
    scheduler(&state)?.delete(&id).await.map_err(sched_error)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Query of `GET automations/{id}/runs`.
#[derive(Debug, Deserialize)]
struct RunsQuery {
    /// Fire instant in Unix milliseconds after which the page starts (the `nextCursor` of the previous page).
    cursor: Option<i64>,
    /// Page size, 1 to 100.
    limit: Option<usize>,
}

/// Maps a stored run to its client body.
#[allow(clippy::redundant_closure_for_method_calls)]
fn run_body(run: dirigent_sched::history::Run) -> AutomationRun {
    AutomationRun {
        id: run.id,
        automation_id: run.automation_id,
        fire_at_utc: run.fire_at.to_rfc3339(),
        state: run.state,
        started_at_utc: run.started_at.to_rfc3339(),
        finished_at_utc: run.finished_at.map(|at| at.to_rfc3339()),
        error: run.error,
    }
}

/// `GET automations/{id}/runs`: one bounded page of the run history, newest fire first. An unknown automation is 404.
async fn runs(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RunsQuery>,
) -> Result<Json<AutomationRunsResponse>, HttpError> {
    let limit = query.limit.unwrap_or(dirigent_sched::history::LIMIT_DEFAULT);
    let page = scheduler(&state)?.runs(&id, query.cursor, limit).await.map_err(sched_error)?;
    Ok(Json(AutomationRunsResponse {
        items: page.items.into_iter().map(run_body).collect(),
        next_cursor: page.next_cursor,
    }))
}

/// `POST automations/{id}/pause`.
async fn pause(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<Automation>, HttpError> {
    Ok(Json(scheduler(&state)?.set_paused(&id, true).await.map_err(sched_error)?))
}

/// `POST automations/{id}/resume`: the next fire is computed from now.
async fn resume(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Automation>, HttpError> {
    Ok(Json(scheduler(&state)?.set_paused(&id, false).await.map_err(sched_error)?))
}

/// `POST automations/{id}/run`: starts one run now. A paused automation is refused with 409 so that a pause the
/// operator set is respected by the route.
async fn run_now(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<AutomationRunResponse>, HttpError> {
    let sched = scheduler(&state)?;
    let automation = sched.get(&id).await.map_err(sched_error)?;
    if !automation.enabled {
        return Err(HttpError::new(ErrorCode::Conflict, "automation is paused"));
    }
    let run_id = sched.run_now(&id).await.map_err(sched_error)?;
    Ok(Json(AutomationRunResponse { run_id }))
}

/// Query of `GET automations/preview`.
#[derive(Debug, Deserialize)]
struct PreviewQuery {
    /// Five-field cron expression.
    expr: Option<String>,
    /// IANA time zone of the expression.
    zone: Option<String>,
    /// Instants wanted, 1 to 10.
    count: Option<usize>,
}

/// `GET automations/preview`: the next instants of a cron expression in a zone, RFC 3339 UTC.
// `chrono` is not a direct dependency of this crate, so the method path cannot be named; the closure is kept.
#[allow(clippy::redundant_closure_for_method_calls)]
async fn preview(
    State(state): State<AppState>,
    Query(query): Query<PreviewQuery>,
) -> Result<Json<AutomationPreviewResponse>, HttpError> {
    let expr = query
        .expr
        .ok_or_else(|| HttpError::new(ErrorCode::BadRequest, "query parameter expr is required"))?;
    let zone = query
        .zone
        .ok_or_else(|| HttpError::new(ErrorCode::BadRequest, "query parameter zone is required"))?;
    let instants = scheduler(&state)?
        .preview(&expr, &zone, query.count.unwrap_or(PREVIEW_DEFAULT))
        .map_err(sched_error)?;
    Ok(Json(AutomationPreviewResponse { instants: instants.iter().map(|at| at.to_rfc3339()).collect() }))
}

/// Longest the driver reads of `GET schedules` may take together. A source that does not answer in time is an error.
const READ_LIMIT: Duration = Duration::from_secs(5);

/// Text of a failed source in `errors`. Driver text can carry paths and daemon detail, so it is never sent.
const SOURCE_FAILED: &str = "the schedules of this agent could not be read";

/// The source tag of a driver's rows, as the read path tags them.
fn source_tag(driver: &dyn AgentDriver) -> ScheduleSource {
    match driver.info().protocol {
        AgentProtocol::Prime => ScheduleSource::Prime,
        _ => ScheduleSource::Hermes,
    }
}

/// `GET schedules`: the merged list of Dirigent automations (one bounded page), Hermes cron jobs and Prime
/// heartbeats. The agent drivers are read through the read path, with no session started. A failing source adds one
/// fixed entry to `errors` and the other rows are still listed.
async fn schedules(State(state): State<AppState>) -> Result<Json<ScheduleListResponse>, HttpError> {
    let page = scheduler(&state)?.list(None, LIST_MAX).await.map_err(sched_error)?;
    let refs: Vec<AgentRef> = state
        .agents
        .iter()
        .map(|driver| AgentRef { agent: driver.info().id.clone(), profile: None })
        .collect();
    let sources: Vec<ReadSource<'_>> = state
        .agents
        .iter()
        .zip(refs.iter())
        .map(|(driver, agent)| ReadSource { driver: driver.as_ref(), agent, heartbeats: true })
        .collect();
    let read = match tokio::time::timeout(READ_LIMIT, read_sources(&sources)).await {
        Ok(read) => read,
        Err(_) => SourceRead {
            rows: Vec::new(),
            errors: state
                .agents
                .iter()
                .map(|driver| SourceError { source: source_tag(driver.as_ref()), message: String::new() })
                .collect(),
        },
    };
    let rows = merged_rows(&page.items, &read.rows, &[]);
    let errors = read
        .errors
        .into_iter()
        .map(|err| {
            tracing::warn!(source = ?err.source, "schedule source could not be read");
            ScheduleSourceError { source: err.source, message: SOURCE_FAILED.to_owned() }
        })
        .collect();
    Ok(Json(ScheduleListResponse { rows, errors }))
}

/// The automation and schedule routes.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::AUTOMATIONS, get(list).post(save))
        .route(routes::AUTOMATION, get(get_one).delete(remove))
        .route(routes::AUTOMATION_PAUSE, post(pause))
        .route(routes::AUTOMATION_RESUME, post(resume))
        .route(routes::AUTOMATION_RUN, post(run_now))
        .route(routes::AUTOMATION_RUNS, get(runs))
        .route(routes::AUTOMATION_PREVIEW, get(preview))
        .route(routes::SCHEDULES, get(schedules))
}
