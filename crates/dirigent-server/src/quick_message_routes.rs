//! Quick message routes (P2 CX8): list, create, update and delete saved composer texts.
//!
//! Every route sits behind the session guard: the router is merged into the guarded group in `app.rs`, so cookie,
//! Origin and CSRF checks apply to the mutating methods.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use dirigent_protocol::api::{ErrorCode, QuickMessageList};
use dirigent_protocol::routes;
use dirigent_store::{Store, StoreError};
use dirigent_types::{QuickMessage, QuickMessageDraft, QuickMessageId, QuickMessagePatch};

use crate::app::AppState;
use crate::error::HttpError;

/// Maps a store error to the HTTP error of the quick message routes.
///
/// Validation failures, duplicate shortcuts and the cap are 400; a missing message is 404; anything else is an
/// internal error whose cause is logged, not returned.
fn quick_error(err: StoreError) -> HttpError {
    match err {
        StoreError::Rejected(message) | StoreError::Conflict(message) => {
            HttpError::new(ErrorCode::BadRequest, message)
        }
        StoreError::NotFound(_) => HttpError::new(ErrorCode::NotFound, "quick message not found"),
        other => {
            tracing::error!(error = %other, "quick message store operation failed");
            HttpError::internal()
        }
    }
}

/// Runs one store call on a blocking thread and maps its error to HTTP.
async fn run<T, F>(state: &AppState, op: F) -> Result<T, HttpError>
where
    F: FnOnce(&Store) -> Result<T, StoreError> + Send + 'static,
    T: Send + 'static,
{
    let store = state.store.clone();
    match tokio::task::spawn_blocking(move || op(&store)).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(err)) => Err(quick_error(err)),
        Err(err) => {
            tracing::error!(error = %err, "blocking quick message task failed");
            Err(HttpError::internal())
        }
    }
}

/// `GET`: all quick messages, ordered by title.
///
/// # Errors
///
/// `Internal` if the store cannot be read.
async fn list(State(state): State<AppState>) -> Result<Json<QuickMessageList>, HttpError> {
    let messages = run(&state, Store::list_quick_messages).await?;
    Ok(Json(QuickMessageList { messages }))
}

/// `POST`: creates a quick message and returns it with its identifier and times.
///
/// # Errors
///
/// `BadRequest` for a limit break, a malformed field or a duplicate shortcut; `Internal` otherwise.
async fn create(
    State(state): State<AppState>,
    Json(draft): Json<QuickMessageDraft>,
) -> Result<Json<QuickMessage>, HttpError> {
    let created = run(&state, move |store| store.create_quick_message(&draft)).await?;
    Ok(Json(created))
}

/// `PATCH` on `{id}`: changes the fields the body sets and returns the stored message.
///
/// # Errors
///
/// `NotFound` for an unknown identifier; `BadRequest` for a limit break or a duplicate shortcut.
async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(patch): Json<QuickMessagePatch>,
) -> Result<Json<QuickMessage>, HttpError> {
    let id = QuickMessageId::new(id);
    let updated = run(&state, move |store| store.update_quick_message(&id, &patch)).await?;
    Ok(Json(updated))
}

/// `DELETE` on `{id}`: removes a quick message and answers 204.
///
/// # Errors
///
/// `NotFound` for an unknown identifier.
async fn remove(State(state): State<AppState>, Path(id): Path<String>) -> Result<Response, HttpError> {
    let id = QuickMessageId::new(id);
    run(&state, move |store| store.delete_quick_message(&id)).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// The quick message routes. Merged into the guarded router by [`crate::app::build_app`].
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route(routes::QUICK_MESSAGES, get(list))
        .route(routes::QUICK_MESSAGE_CREATE, post(create))
        .route(routes::QUICK_MESSAGE_UPDATE, patch(update))
        .route(routes::QUICK_MESSAGE_DELETE, delete(remove))
}
