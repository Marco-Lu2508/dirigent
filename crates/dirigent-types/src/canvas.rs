//! Canvas wire types (P4 PB14): boards of positioned items that point at chats, files, terminals or notes. The store
//! enforces the limit of 200 items per board; these types only describe the data.

use serde::{Deserialize, Serialize};

/// Identifier of a canvas board. The server generates it; on the wire it is an opaque string.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BoardId(pub String);

impl BoardId {
    /// Wraps any string-like value.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The identifier as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What a canvas item points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CanvasKind {
    /// A chat session.
    Chat,
    /// A file of the project.
    File,
    /// A terminal.
    Terminal,
    /// A free note.
    Note,
}

/// One item on a board, in board units.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CanvasItem {
    /// Identifier, unique within the board.
    pub id: u64,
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
    /// Stacking order; larger is in front.
    pub z: i32,
    /// Identifier of the referenced object (session, path, terminal or note text key).
    pub ref_id: String,
}

// The coordinates are `f64`, so the derive cannot provide `Eq`; `GlobalEvent` needs it. A stored item never holds NaN
// (the store refuses non-finite coordinates), so equality is reflexive for values the server sends.
impl Eq for CanvasItem {}

/// Canvas events. The tag is `type`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CanvasEvent {
    /// An item moved.
    Moved {
        /// The item.
        id: u64,
        /// New left edge.
        x: f64,
        /// New top edge.
        y: f64,
    },
    /// An item was added.
    Added(CanvasItem),
    /// An item was removed.
    Removed {
        /// The item.
        id: u64,
    },
}

// Same reasoning as `CanvasItem`: the `f64` coordinates of `Moved` are finite for every stored event.
impl Eq for CanvasEvent {}
