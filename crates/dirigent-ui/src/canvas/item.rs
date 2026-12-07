//! Board items as the UI shows them (P4 PB14): the label of each kind, the snapping grid, the hit test and the drag rule.
//! Items come from the server and are untrusted: the label is the reference text, rendered only as a text node.

use dirigent_types::{CanvasItem, CanvasKind, Rect};

/// Grid step, in board units, that a dropped item snaps to.
pub const SNAP_STEP: f64 = 16.0;

/// Largest number of items the UI keeps for one board. Items beyond it are dropped in arrival order.
pub const MAX_ITEMS: usize = 200;

/// Longest label shown on an item, in characters. The rest is cut; the full text is never rendered.
pub const MAX_LABEL_CHARS: usize = 200;

/// The CSS class that selects the icon of a kind.
#[must_use]
pub fn kind_class(kind: CanvasKind) -> &'static str {
    match kind {
        CanvasKind::Chat => "canvas-item-chat",
        CanvasKind::File => "canvas-item-file",
        CanvasKind::Terminal => "canvas-item-terminal",
        CanvasKind::Note => "canvas-item-note",
    }
}

/// The text an item shows. Chats and files show their reference as the title, a terminal shows its session name and a
/// note shows its text. The value is cut to [`MAX_LABEL_CHARS`] characters.
#[must_use]
pub fn label(item: &CanvasItem) -> String {
    item.ref_id.chars().take(MAX_LABEL_CHARS).collect()
}

/// The rectangle of an item in board units.
#[must_use]
pub fn rect_of(item: &CanvasItem) -> Rect {
    Rect { x: item.x, y: item.y, w: item.w, h: item.h }
}

/// Snaps a board coordinate to the grid. `None` for a non-finite value.
#[must_use]
pub fn snap(value: f64) -> Option<f64> {
    if value.is_finite() { Some((value / SNAP_STEP).round() * SNAP_STEP) } else { None }
}

/// The topmost item under a board point: the item with the largest `z` whose rectangle contains the point (edges
/// included). `None` for a non-finite point.
#[must_use]
pub fn hit_test(items: &[CanvasItem], point: (f64, f64)) -> Option<u64> {
    if !point.0.is_finite() || !point.1.is_finite() {
        return None;
    }
    items
        .iter()
        .filter(|i| point.0 >= i.x && point.0 <= i.x + i.w && point.1 >= i.y && point.1 <= i.y + i.h)
        .max_by_key(|i| i.z)
        .map(|i| i.id)
}

/// The position an item lands on after a drag by `(dx, dy)` board units from `(x, y)`: the new position is snapped to
/// the grid. `None` when a value is non-finite, so the caller keeps the item where it was.
#[must_use]
pub fn dropped_at(x: f64, y: f64, dx: f64, dy: f64) -> Option<(f64, f64)> {
    let nx = snap(x + dx)?;
    let ny = snap(y + dy)?;
    Some((nx, ny))
}
