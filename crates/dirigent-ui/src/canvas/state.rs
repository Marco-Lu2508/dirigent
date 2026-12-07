//! The canvas state of the UI (P4 PB14): the items of the shown board, the camera and the selection. `CanvasState::apply`
//! folds the board events of the stream into it. Pure: no DOM, tested natively in `tests/canvas_ui.rs`.

use dirigent_types::{BoardId, CanvasEvent, CanvasItem};

use super::camera::Camera;
use super::item::MAX_ITEMS;

/// The board the UI shows, with its items, the camera and the selected item.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CanvasState {
    /// The board shown, if any.
    pub board: Option<BoardId>,
    /// The items of the board, lowest `z` first, at most [`MAX_ITEMS`].
    pub items: Vec<CanvasItem>,
    /// Pan and zoom of the board.
    pub camera: Camera,
    /// The selected item, if any.
    pub selected: Option<u64>,
}

impl CanvasState {
    /// Shows `board` with `items`, replacing the previous content and resetting the camera. Items beyond
    /// [`MAX_ITEMS`] are dropped, and items with non-finite coordinates are refused.
    pub fn show(&mut self, board: BoardId, items: Vec<CanvasItem>) {
        self.board = Some(board);
        self.items = items
            .into_iter()
            .filter(|i| i.x.is_finite() && i.y.is_finite() && i.w.is_finite() && i.h.is_finite())
            .take(MAX_ITEMS)
            .collect();
        self.items.sort_by_key(|i| i.z);
        self.camera = Camera::default();
        self.selected = None;
    }

    /// Folds one board event into the state. Events for another board are the caller's to filter: the event carries no
    /// board id, so `apply` only changes the board shown. A `Moved` event for an unknown item is ignored.
    pub fn apply(&mut self, event: &CanvasEvent) {
        match event {
            CanvasEvent::Moved { id, x, y } => {
                if !x.is_finite() || !y.is_finite() {
                    return;
                }
                if let Some(item) = self.items.iter_mut().find(|i| i.id == *id) {
                    item.x = *x;
                    item.y = *y;
                }
            }
            CanvasEvent::Added(item) => {
                if !item.x.is_finite() || !item.y.is_finite() || !item.w.is_finite() || !item.h.is_finite() {
                    return;
                }
                if self.items.len() >= MAX_ITEMS || self.items.iter().any(|i| i.id == item.id) {
                    return;
                }
                self.items.push(item.clone());
                self.items.sort_by_key(|i| i.z);
            }
            CanvasEvent::Removed { id } => {
                self.items.retain(|i| i.id != *id);
                if self.selected == Some(*id) {
                    self.selected = None;
                }
            }
        }
    }
}
