//! The history routes. Every call into the service runs on the blocking pool.

use std::sync::{Arc, OnceLock};

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use dirigent_history::{HistoryError, LoadedSession, SearchFilter, SearchQuery, SessionKey};
use dirigent_protocol::api::{
    Ack, ErrorCode, HistoryListRequest, HistoryListResponse, HistoryRef, HistoryRefreshRequest,
    HistorySearchRequest, HistorySearchResponse, HistoryStatusResponse, HistoryTranscriptResponse,
};
use dirigent_protocol::routes;
use dirigent_types::{
    AgentBinding, HistoryFilter, HistoryHit, SessionEvent, SessionEventKind, SessionId, SessionInfo,
    SessionState,
};

use super::{HistoryHandle, convert};
use crate::app::AppState;
use crate::error::HttpError;
use crate::sessions::blocking;

const LIST_DEFAULT: usize = 200;
const LIST_MAX: usize = 500;
const SEARCH_DEFAULT: usize = 50;
const SEARCH_MAX: usize = 100;
const QUERY_MAX_BYTES: usize = 512;

/// The history routes.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::HISTORY_LIST, post(list))
        .route(routes::HISTORY_SEARCH, post(search))
        .route(routes::HISTORY_TRANSCRIPT, post(transcript))
        .route(routes::HISTORY_STATUS, post(status))
        .route(routes::HISTORY_REFRESH, post(refresh))
        .route(routes::HISTORY_OPEN, post(open))
}

/// Serialises `HISTORY_OPEN`, so two opens of one history session cannot both create a Dirigent session.
static OPEN_GATE: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

/// Reads one history session from its agent's store on the blocking pool.
async fn load_session(state: &AppState, key: SessionKey) -> Result<LoadedSession, HttpError> {
    let handle = Arc::clone(&state.history);
    tokio::task::spawn_blocking(move || match handle.service() {
        Some(service) => service.load(&key).map_err(|err| failed(&err)),
        None => Err(HttpError::new(ErrorCode::NotFound, "history session not found")),
    })
    .await
    .map_err(|_| HttpError::internal())?
}

/// `HISTORY_OPEN`: the Dirigent session for a history session, created on first use.
///
/// The new session is stored closed, holds the history transcript as its events and carries the agent's session id
/// for lazy resume (CV-25): no driver starts until its first message. Opening the same history session again returns
/// the Dirigent session it already has (same agent, agent session id and folder), when that one is not archived.
///
/// # Errors
///
/// `NotFound` for an unknown key; `BadRequest` for a malformed one; `Unsupported` for a sub-agent session or one with
/// no working directory; `AgentUnavailable` when the agent is not configured or not available; `Internal` for store
/// failures.
async fn open(
    State(state): State<AppState>,
    Json(req): Json<HistoryRef>,
) -> Result<Json<SessionInfo>, HttpError> {
    let key = key(&req.key)?;
    let _gate = OPEN_GATE.get_or_init(|| tokio::sync::Mutex::new(())).lock().await;
    let loaded = load_session(&state, key).await?;
    let meta = loaded.meta;
    if meta.parent.is_some() {
        return Err(HttpError::new(ErrorCode::Unsupported, "A sub-agent session cannot be continued."));
    }
    let Some(cwd) = meta.cwd.clone() else {
        return Err(HttpError::new(
            ErrorCode::Unsupported,
            "The session records no working directory, so it cannot be continued.",
        ));
    };
    let agent_id = meta.key.agent_id.clone();
    let native_id = meta.key.native_id.clone();
    let driver =
        state.sessions.driver(&agent_id).filter(|driver| driver.info().available).ok_or_else(|| {
            HttpError::new(
                ErrorCode::AgentUnavailable,
                format!("agent {} is not available", agent_id.as_str()),
            )
        })?;
    let title = meta.title.clone().unwrap_or_else(|| driver.info().name.clone());
    let items = loaded.transcript.items;
    let store = Arc::clone(&state.store);
    let (info, created) = blocking(move || {
        let existing = store.list_sessions()?.into_iter().find(|s| {
            s.agent_id == agent_id
                && s.agent_session_id.as_deref() == Some(native_id.as_str())
                && s.cwd == cwd
        });
        if let Some(existing) = existing {
            return Ok((existing, false));
        }
        let now = crate::sessions::now_ms();
        let info = SessionInfo {
            id: SessionId::new(uuid::Uuid::now_v7().to_string()),
            agent_id,
            title,
            cwd,
            state: SessionState::Closed,
            created_at_ms: now,
            updated_at_ms: now,
            project_id: None,
            archived_at_ms: None,
            forked_from: None,
            activity: None,
            agent_session_id: Some(native_id.clone()),
            profile: None,
        };
        store.insert_session(&info)?;
        store.set_agent_binding(&info.id, Some(&AgentBinding::new(native_id)))?;
        let mut kinds = vec![SessionEventKind::Created(info.clone())];
        kinds.extend(items.into_iter().map(SessionEventKind::ItemAdded));
        store.append_events(&info.id, &kinds)?;
        Ok((info, true))
    })
    .await?;
    if created {
        state.sessions.hub().publish(SessionEvent {
            session_id: info.id.clone(),
            kind: SessionEventKind::Created(info.clone()),
        });
    }
    Ok(Json(info))
}

fn filter(wire: HistoryFilter) -> SearchFilter {
    SearchFilter {
        agents: wire.agents,
        project: wire.project,
        models: wire.models,
        updated_from_ms: wire.updated_from_ms,
        updated_to_ms: wire.updated_to_ms,
    }
}

/// `limit` checked against `1..=max`, or `default` when absent.
fn limit(requested: Option<u32>, default: usize, max: usize) -> Result<usize, HttpError> {
    let Some(value) = requested else { return Ok(default) };
    match usize::try_from(value) {
        Ok(value) if (1..=max).contains(&value) => Ok(value),
        _ => Err(HttpError::new(ErrorCode::BadRequest, format!("limit must be between 1 and {max}"))),
    }
}

fn key(text: &str) -> Result<SessionKey, HttpError> {
    text.parse().map_err(|_| HttpError::new(ErrorCode::BadRequest, "not a history session key"))
}

fn failed(err: &HistoryError) -> HttpError {
    match err {
        HistoryError::NotFound(_) | HistoryError::UnknownSource(_) => {
            HttpError::new(ErrorCode::NotFound, "history session not found")
        }
        other => {
            tracing::error!(error = %other, "history request failed");
            HttpError::internal()
        }
    }
}

/// Runs `work` on the blocking pool with the service, or answers `empty` while there is none.
async fn with_service<T: Send + 'static>(
    handle: &std::sync::Arc<HistoryHandle>,
    empty: T,
    work: impl FnOnce(&dirigent_history::HistoryService) -> Result<T, HttpError> + Send + 'static,
) -> Result<T, HttpError> {
    let handle = std::sync::Arc::clone(handle);
    tokio::task::spawn_blocking(move || match handle.service() {
        Some(service) => work(service),
        None => Ok(empty),
    })
    .await
    .map_err(|_| HttpError::internal())?
}

async fn list(
    State(state): State<AppState>,
    Json(req): Json<HistoryListRequest>,
) -> Result<Json<HistoryListResponse>, HttpError> {
    let count = limit(req.limit, LIST_DEFAULT, LIST_MAX)?;
    let after = req
        .cursor
        .as_deref()
        .map(str::parse)
        .transpose()
        .map_err(|_| HttpError::new(ErrorCode::BadRequest, "not a list cursor"))?;
    let filter = filter(req.filter);
    let empty = HistoryListResponse { sessions: Vec::new(), next_cursor: None };
    let response = with_service(&state.history, empty, move |service| {
        let page = service.list(&filter, after.as_ref(), count).map_err(|err| failed(&err))?;
        Ok(HistoryListResponse {
            sessions: page.entries.iter().map(convert::session).collect(),
            next_cursor: page.next.map(|cursor| cursor.to_string()),
        })
    })
    .await?;
    Ok(Json(response))
}

async fn search(
    State(state): State<AppState>,
    Json(req): Json<HistorySearchRequest>,
) -> Result<Json<HistorySearchResponse>, HttpError> {
    if req.query.len() > QUERY_MAX_BYTES {
        return Err(HttpError::new(
            ErrorCode::BadRequest,
            format!("query is longer than {QUERY_MAX_BYTES} bytes"),
        ));
    }
    let count = limit(req.limit, SEARCH_DEFAULT, SEARCH_MAX)?;
    let mut query = SearchQuery::new(req.query);
    query.filter = filter(req.filter);
    query.limit = count;
    let started = std::time::Instant::now();
    let empty = HistorySearchResponse { hits: Vec::new(), took_ms: 0 };
    let mut response = with_service(&state.history, empty, move |service| {
        let results = service.search(&query).map_err(|err| failed(&err))?;
        let hits = results
            .iter()
            .map(|result| HistoryHit {
                session: convert::session(&result.entry),
                item_index: result.hit.item_index,
                snippet: result.hit.snippet.as_ref().map(convert::snippet),
            })
            .collect();
        Ok(HistorySearchResponse { hits, took_ms: 0 })
    })
    .await?;
    response.took_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
    Ok(Json(response))
}

async fn transcript(
    State(state): State<AppState>,
    Json(req): Json<HistoryRef>,
) -> Result<Json<HistoryTranscriptResponse>, HttpError> {
    let key = key(&req.key)?;
    let handle = std::sync::Arc::clone(&state.history);
    let loaded = tokio::task::spawn_blocking(move || match handle.service() {
        Some(service) => service.load(&key).map_err(|err| failed(&err)),
        None => Err(HttpError::new(ErrorCode::NotFound, "history session not found")),
    })
    .await
    .map_err(|_| HttpError::internal())??;
    Ok(Json(HistoryTranscriptResponse {
        session: convert::meta_session(&loaded.meta),
        items: loaded.transcript.items,
        skipped_lines: loaded.skipped_lines,
    }))
}

async fn status(State(state): State<AppState>) -> Result<Json<HistoryStatusResponse>, HttpError> {
    let handle = std::sync::Arc::clone(&state.history);
    let document = tokio::task::spawn_blocking(move || handle.status_document())
        .await
        .map_err(|_| HttpError::internal())?;
    Ok(Json(document))
}

async fn refresh(
    State(state): State<AppState>,
    Json(req): Json<HistoryRefreshRequest>,
) -> Result<Json<Ack>, HttpError> {
    if let Some(service) = state.history.service() {
        service.refresh(req.agent_id);
    }
    Ok(Json(Ack { ok: true }))
}
