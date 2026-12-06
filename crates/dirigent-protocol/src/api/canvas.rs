//! Bodies of the canvas routes (P4). The item and board types are in `dirigent_types`.

use dirigent_types::{BoardId, CanvasItem, CanvasKind};
use serde::{Deserialize, Serialize};

/// Body of [`crate::routes::CANVAS_BOARDS`] (`POST`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateBoardRequest {
    /// Name of the board, shown in the board list.
    pub name: String,
}

/// Response of [`crate::routes::CANVAS_BOARDS`] (`POST`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateBoardResponse {
    /// The new board.
    pub board: BoardId,
}

/// Response of [`crate::routes::CANVAS_BOARDS`] (`GET`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardsResponse {
    /// The boards of the caller, in creation order.
    pub boards: Vec<BoardId>,
}

/// Response of [`crate::routes::CANVAS_ITEMS`] (`GET`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItemsResponse {
    /// The items of the board, lowest `z` first.
    pub items: Vec<CanvasItem>,
}

/// Body of [`crate::routes::CANVAS_ITEMS`] (`POST`): the item to add. The id is assigned by the server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AddItemRequest {
    /// What the item points at.
    pub kind: CanvasKind,
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub w: f64,
    /// Height.
    pub h: f64,
    /// Stacking order.
    pub z: i32,
    /// Identifier of the referenced object.
    pub ref_id: String,
}

/// Body of [`crate::routes::CANVAS_ITEM`] (`PATCH`): the new position of the item.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MoveItemRequest {
    /// New left edge.
    pub x: f64,
    /// New top edge.
    pub y: f64,
}
