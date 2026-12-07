//! Browser calls of the canvas pane (UIW1): the board list, the items of a board, and the three writes (create board, add
//! note, remove item). Errors are the fixed notice [`CANVAS_FAILED`], never server text. Browser glue: compiles for wasm32,
//! the choices it makes are in `pick`.

use dirigent_protocol::api::{
    AddItemRequest, BoardsResponse, CreateBoardRequest, CreateBoardResponse, ItemsResponse,
};
use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_types::{BoardId, CanvasItem};
use gloo_net::http::Request;
use serde::de::DeserializeOwned;
use web_sys::RequestCredentials;

use super::pick::encode_segment;
use crate::api::post;

/// The fixed notice of a failed canvas call.
pub const CANVAS_FAILED: &str = "Canvas request failed";

/// Fetches a `GET` route and decodes its JSON body.
async fn get_json<R: DeserializeOwned>(path: &str) -> Result<R, &'static str> {
    let response = Request::get(path)
        .credentials(RequestCredentials::Include)
        .send()
        .await
        .map_err(|_| CANVAS_FAILED)?;
    if !response.ok() {
        return Err(CANVAS_FAILED);
    }
    response.json::<R>().await.map_err(|_| CANVAS_FAILED)
}

/// The items route of `board`.
fn items_path(board: &BoardId) -> String {
    routes::CANVAS_ITEMS.replace("{id}", &encode_segment(board.as_str()))
}

/// The route of one item of `board`.
fn item_path(board: &BoardId, item: u64) -> String {
    routes::CANVAS_ITEM.replace("{id}", &encode_segment(board.as_str())).replace("{item}", &item.to_string())
}

/// The board ids of the caller, in creation order.
///
/// # Errors
///
/// Returns [`CANVAS_FAILED`] on transport failure, non-2xx status or an undecodable body.
pub async fn list_boards() -> Result<Vec<BoardId>, &'static str> {
    get_json::<BoardsResponse>(routes::CANVAS_BOARDS).await.map(|body| body.boards)
}

/// The items of `board`, lowest `z` first.
///
/// # Errors
///
/// Returns [`CANVAS_FAILED`] on transport failure, non-2xx status or an undecodable body.
pub async fn list_items(board: &BoardId) -> Result<Vec<CanvasItem>, &'static str> {
    get_json::<ItemsResponse>(&items_path(board)).await.map(|body| body.items)
}

/// Creates a board named `name` and returns its id.
///
/// # Errors
///
/// Returns [`CANVAS_FAILED`] when the server refuses the request.
pub async fn create_board(csrf: &str, name: &str) -> Result<BoardId, &'static str> {
    let body = CreateBoardRequest { name: name.to_owned() };
    post::<_, CreateBoardResponse>(routes::CANVAS_BOARDS, Some(csrf), &body)
        .await
        .map(|created| created.board)
        .map_err(|_| CANVAS_FAILED)
}

/// Adds an item to `board` and returns it as stored, with its server-assigned id.
///
/// # Errors
///
/// Returns [`CANVAS_FAILED`] when the server refuses the request (for example a full board).
pub async fn add_item(
    csrf: &str,
    board: &BoardId,
    request: &AddItemRequest,
) -> Result<CanvasItem, &'static str> {
    post::<_, CanvasItem>(&items_path(board), Some(csrf), request).await.map_err(|_| CANVAS_FAILED)
}

/// Removes item `item` from `board`. The `DELETE` carries the CSRF header, which the server checks on every mutation.
///
/// # Errors
///
/// Returns [`CANVAS_FAILED`] on transport failure or a non-2xx status.
pub async fn remove_item(csrf: &str, board: &BoardId, item: u64) -> Result<(), &'static str> {
    let response = Request::delete(&item_path(board, item))
        .credentials(RequestCredentials::Include)
        .header(CSRF_HEADER, csrf)
        .send()
        .await
        .map_err(|_| CANVAS_FAILED)?;
    if response.ok() { Ok(()) } else { Err(CANVAS_FAILED) }
}
