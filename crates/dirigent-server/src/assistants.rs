//! Personal assistants: named, server-stored setups (name, agent, options, standing
//! instructions) a session can be started from. Persisted as one JSON document in
//! the settings store under [`KEY`]; the store is the source of truth, so assistants
//! survive restarts without a dedicated table.
//!
//! Honesty note: the workbench composer has no @-mention tabs today (mentions are
//! session-to-session links, see `tag_routes`), so assistants are an API plus a
//! stored document — a composer picker that sources assistants is follow-up work.

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use dirigent_protocol::api::{
    Ack, AssistantDeleteRequest, AssistantList, AssistantUpsertRequest, ErrorCode, PersonalAssistant,
};
use dirigent_protocol::routes;

use crate::app::AppState;
use crate::error::HttpError;

/// Settings key of the assistants document.
pub(crate) const KEY: &str = "assistants";

/// The personal-assistant routes.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::ASSISTANTS, post(upsert_or_list))
        .route(routes::ASSISTANT_DELETE, post(delete))
}

/// `POST /api/v1/assistants`: an empty body lists; a body with a name upserts.
async fn upsert_or_list(
    State(state): State<AppState>,
    Json(req): Json<serde_json::Value>,
) -> Result<Json<AssistantList>, HttpError> {
    if req.get("name").is_none() {
        return Ok(Json(AssistantList { assistants: list(&state).await? }));
    }
    let request: AssistantUpsertRequest = serde_json::from_value(req)
        .map_err(|_| HttpError::new(ErrorCode::BadRequest, "invalid assistant body"))?;
    let saved = upsert(&state, request).await?;
    Ok(Json(AssistantList { assistants: saved }))
}

/// `POST /api/v1/assistants/delete`.
async fn delete(
    State(state): State<AppState>,
    Json(req): Json<AssistantDeleteRequest>,
) -> Result<Json<Ack>, HttpError> {
    let mut assistants = list(&state).await?;
    let before = assistants.len();
    assistants.retain(|assistant| assistant.id != req.id);
    if assistants.len() == before {
        return Err(HttpError::new(ErrorCode::NotFound, "no such assistant"));
    }
    save(&state, &assistants).await?;
    Ok(Json(Ack::OK))
}

async fn list(state: &AppState) -> Result<Vec<PersonalAssistant>, HttpError> {
    let store = std::sync::Arc::clone(&state.store);
    let value = tokio::task::spawn_blocking(move || store.get_setting(KEY))
        .await
        .map_err(|_| HttpError::internal())?
        .map_err(|_| HttpError::internal())?;
    let mut assistants: Vec<PersonalAssistant> =
        value.as_ref().and_then(|document| serde_json::from_value(document.clone()).ok()).unwrap_or_default();
    assistants.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    Ok(assistants)
}

async fn upsert(
    state: &AppState,
    request: AssistantUpsertRequest,
) -> Result<Vec<PersonalAssistant>, HttpError> {
    if request.name.trim().is_empty() {
        return Err(HttpError::new(ErrorCode::BadRequest, "assistant name must not be empty"));
    }
    let mut assistants = list(state).await?;
    let id = match request.id.as_deref().filter(|id| !id.is_empty()) {
        Some(existing) => existing.to_owned(),
        None => format!("assistant-{}", uuid::Uuid::now_v7()),
    };
    let assistant = PersonalAssistant {
        id: id.clone(),
        name: request.name,
        agent_id: request.agent_id,
        options: request.options,
        standing_instructions: request.standing_instructions,
    };
    match assistants.iter_mut().find(|known| known.id == id) {
        Some(known) => *known = assistant,
        None => assistants.push(assistant),
    }
    assistants.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    save(state, &assistants).await?;
    Ok(assistants)
}

async fn save(state: &AppState, assistants: &[PersonalAssistant]) -> Result<(), HttpError> {
    let document = serde_json::to_value(assistants).map_err(|_| HttpError::internal())?;
    let store = std::sync::Arc::clone(&state.store);
    tokio::task::spawn_blocking(move || store.set_setting(KEY, &document))
        .await
        .map_err(|_| HttpError::internal())?
        .map_err(|_| HttpError::internal())
}
