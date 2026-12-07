//! Routes of the canvas service (P4 PB13): boards and their items. The guard middleware (`require_session`) checks the
//! pairing and the Origin, and checks CSRF on `POST` only; every mutating handler here also checks the CSRF header, so
//! `PATCH` and `DELETE` need it too. Store errors map to fixed messages; no store text reaches a response.

use axum::extract::{Extension, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch};
use axum::{Json, Router};
use dirigent_protocol::api::{
    AddItemRequest, BoardsResponse, CreateBoardRequest, CreateBoardResponse, ItemsResponse, MoveItemRequest,
};
use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_store::{AuthSession, CanvasError, CanvasStore};
use dirigent_types::{BoardId, CanvasEvent, CanvasItem, GlobalEvent};
use serde::Serialize;

use crate::app::AppState;
use crate::auth::constant_time_eq;

/// An error on the wire: an HTTP status, a stable machine code and a fixed message that is safe to show.
#[derive(Debug, Serialize)]
pub struct CanvasHttpError {
    /// Stable machine-readable category.
    code: &'static str,
    /// Text the UI can show.
    message: &'static str,
    /// The HTTP status; not part of the body.
    #[serde(skip)]
    status: StatusCode,
}

impl IntoResponse for CanvasHttpError {
    fn into_response(self) -> Response {
        let status = self.status;
        (status, Json(self)).into_response()
    }
}

/// Builds an error from its parts.
fn err(status: StatusCode, code: &'static str, message: &'static str) -> CanvasHttpError {
    CanvasHttpError { code, message, status }
}

/// The 500 answer. The cause is logged by the caller, never returned.
fn internal() -> CanvasHttpError {
    err(StatusCode::INTERNAL_SERVER_ERROR, "internal", "internal error")
}

/// Maps a store error to its status: `BoardFull` 409, `BadCoordinate` and `BadRefId` 422, an unknown item 404.
fn from_canvas(error: CanvasError) -> CanvasHttpError {
    match error {
        CanvasError::BoardFull => err(StatusCode::CONFLICT, "board_full", "board is full"),
        CanvasError::BadCoordinate => {
            err(StatusCode::UNPROCESSABLE_ENTITY, "bad_coordinate", "coordinate must be a finite number")
        }
        CanvasError::BadRefId => {
            err(StatusCode::UNPROCESSABLE_ENTITY, "bad_ref_id", "ref_id must be 1 to 128 bytes")
        }
        CanvasError::NotFound(_) => err(StatusCode::NOT_FOUND, "not_found", "canvas item not found"),
        CanvasError::Store(other) => {
            tracing::error!(error = %other, "canvas store operation failed");
            internal()
        }
    }
}

/// CSRF check of a mutating handler: the header must equal the session's token, compared in constant time.
fn check_csrf(headers: &HeaderMap, auth: &AuthSession) -> Result<(), CanvasHttpError> {
    let supplied = headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if !supplied.is_empty() && constant_time_eq(supplied, &auth.csrf_token) {
        Ok(())
    } else {
        Err(err(StatusCode::FORBIDDEN, "forbidden", "missing or invalid CSRF token"))
    }
}

/// Whether `board` exists. The store does not check it, so every route that takes a board id checks it first.
fn board_exists(canvas: CanvasStore<'_>, board: &BoardId) -> Result<bool, CanvasError> {
    Ok(canvas.list_boards()?.contains(board))
}

/// Runs a store closure on a blocking thread. `None` from the closure means the board does not exist (404).
async fn blocking<T, F>(f: F) -> Result<T, CanvasHttpError>
where
    F: FnOnce() -> Result<Option<T>, CanvasError> + Send + 'static,
    T: Send + 'static,
{
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(Some(value))) => Ok(value),
        Ok(Ok(None)) => Err(err(StatusCode::NOT_FOUND, "board_not_found", "board not found")),
        Ok(Err(error)) => Err(from_canvas(error)),
        Err(join) => {
            tracing::error!(error = %join, "canvas task failed");
            Err(internal())
        }
    }
}

/// `GET canvas/boards`: every board, in creation order.
async fn list_boards(State(state): State<AppState>) -> Result<Json<BoardsResponse>, CanvasHttpError> {
    let store = state.store.clone();
    let boards = blocking(move || Ok(Some(store.canvas().list_boards()?))).await?;
    Ok(Json(BoardsResponse { boards }))
}

/// `POST canvas/boards`: creates an empty board named by the body.
async fn create_board(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Json(body): Json<CreateBoardRequest>,
) -> Result<(StatusCode, Json<CreateBoardResponse>), CanvasHttpError> {
    check_csrf(&headers, &auth)?;
    let store = state.store.clone();
    let board = blocking(move || Ok(Some(store.canvas().create_board(&body.name)?))).await?;
    Ok((StatusCode::CREATED, Json(CreateBoardResponse { board })))
}

/// `GET canvas/boards/{id}/items`: the items of a board, lowest `z` first.
async fn list_items(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ItemsResponse>, CanvasHttpError> {
    let store = state.store.clone();
    let board = BoardId::new(id);
    let items = blocking(move || {
        let canvas = store.canvas();
        if !board_exists(canvas, &board)? {
            return Ok(None);
        }
        Ok(Some(canvas.items(&board)?))
    })
    .await?;
    Ok(Json(ItemsResponse { items }))
}

/// `POST canvas/boards/{id}/items`: adds an item. The server picks the identifier: one more than the largest on the
/// board, or 1 for an empty board. Publishes `CanvasEvent::Added` with the stored item.
async fn add_item(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<AddItemRequest>,
) -> Result<(StatusCode, Json<CanvasItem>), CanvasHttpError> {
    check_csrf(&headers, &auth)?;
    let store = state.store.clone();
    let board = BoardId::new(id);
    let item = blocking(move || {
        let canvas = store.canvas();
        if !board_exists(canvas, &board)? {
            return Ok(None);
        }
        let next =
            canvas.items(&board)?.iter().map(|item| item.id).max().map_or(1, |max| max.saturating_add(1));
        let item = CanvasItem {
            id: next,
            kind: body.kind,
            x: body.x,
            y: body.y,
            w: body.w,
            h: body.h,
            z: body.z,
            ref_id: body.ref_id,
        };
        canvas.add_item(&board, item.clone())?;
        Ok(Some(item))
    })
    .await?;
    state.hub.publish_global(GlobalEvent::Canvas(CanvasEvent::Added(item.clone())));
    Ok((StatusCode::CREATED, Json(item)))
}

/// `PATCH canvas/boards/{id}/items/{item}`: moves an item to a new position. Publishes `CanvasEvent::Moved`.
async fn move_item(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Path((id, item)): Path<(String, u64)>,
    Json(body): Json<MoveItemRequest>,
) -> Result<StatusCode, CanvasHttpError> {
    check_csrf(&headers, &auth)?;
    let store = state.store.clone();
    let board = BoardId::new(id);
    blocking(move || {
        let canvas = store.canvas();
        if !board_exists(canvas, &board)? {
            return Ok(None);
        }
        canvas.move_item(&board, item, body.x, body.y)?;
        Ok(Some(()))
    })
    .await?;
    state.hub.publish_global(GlobalEvent::Canvas(CanvasEvent::Moved { id: item, x: body.x, y: body.y }));
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE canvas/boards/{id}/items/{item}`: removes an item. Publishes `CanvasEvent::Removed` only when an item was
/// actually removed; removing an unknown item is 204 and publishes nothing.
async fn remove_item(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Path((id, item)): Path<(String, u64)>,
) -> Result<StatusCode, CanvasHttpError> {
    check_csrf(&headers, &auth)?;
    let store = state.store.clone();
    let board = BoardId::new(id);
    let existed = blocking(move || {
        let canvas = store.canvas();
        if !board_exists(canvas, &board)? {
            return Ok(None);
        }
        let existed = canvas.items(&board)?.iter().any(|stored| stored.id == item);
        canvas.remove_item(&board, item)?;
        Ok(Some(existed))
    })
    .await?;
    if existed {
        state.hub.publish_global(GlobalEvent::Canvas(CanvasEvent::Removed { id: item }));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// The canvas routes. Merged into the guarded router by `routes::router`.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::CANVAS_BOARDS, get(list_boards).post(create_board))
        .route(routes::CANVAS_ITEMS, get(list_items).post(add_item))
        .route(routes::CANVAS_ITEM, patch(move_item).delete(remove_item))
}
