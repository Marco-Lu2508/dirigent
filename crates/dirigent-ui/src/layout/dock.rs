//! Tab dragging between panes, closing and new panes, on top of `tree`. Pure: the component feeds pointer positions
//! and rectangles in and applies the `LayoutNode` that comes out.
//!
//! A drop on a pane's tab strip inserts the tab at the pointer's index; a drop on the middle of a pane appends it to
//! that pane's tabs; a drop on a pane's edge moves the dragged pane (all its tabs) next to the target, because a
//! panel can be shown only once.

use dirigent_types::{Axis, LayoutNode, PanelId};

use super::state::panels_in_order;
use super::tree::{LayoutError, contains, move_tab, pane, remove_pane, replace_pane, split, tabs_of};

/// Share of a pane's width or height at each edge that counts as an edge drop.
pub const EDGE_FRACTION: f64 = 0.25;
/// Pointer travel in pixels before a press on a tab becomes a drag.
pub const DRAG_THRESHOLD: f64 = 4.0;

/// A rectangle in viewport pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub w: f64,
    /// Height.
    pub h: f64,
}

/// Where a dragged tab would land.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropTarget {
    /// Into the tab strip of `panel`'s pane at this index.
    Tabs { panel: PanelId, index: usize },
    /// Appended to the tabs of `panel`'s pane.
    Center { panel: PanelId },
    /// The dragged pane moves next to `panel`'s pane: `first` puts it left or above.
    Edge { panel: PanelId, axis: Axis, first: bool },
}

/// Whether a press that moved by (`dx`, `dy`) is a drag rather than a click.
#[must_use]
pub fn is_drag(dx: f64, dy: f64) -> bool {
    dx.hypot(dy) >= DRAG_THRESHOLD
}

/// The drop target under the pointer at (`px`, `py`) for the pane of `panel` occupying `rect`, whose tab strip is the
/// top `strip_h` pixels and whose tabs have the horizontal midpoints `tab_mids`. `rtl` mirrors the horizontal
/// decisions (tab index and first/second side) for right-to-left documents. `None` outside the rectangle.
#[must_use]
pub fn drop_target(
    panel: PanelId,
    rect: Rect,
    strip_h: f64,
    tab_mids: &[f64],
    (px, py): (f64, f64),
    rtl: bool,
) -> Option<DropTarget> {
    let inside = px >= rect.x && px < rect.x + rect.w && py >= rect.y && py < rect.y + rect.h;
    if !inside || rect.w <= 0.0 || rect.h <= 0.0 {
        return None;
    }
    if py < rect.y + strip_h {
        let index = tab_mids.iter().filter(|mid| (**mid < px) != rtl).count();
        return Some(DropTarget::Tabs { panel, index });
    }
    let fx = (px - rect.x) / rect.w;
    let fy = (py - rect.y - strip_h) / (rect.h - strip_h).max(1.0);
    let (dx, dy) = ((fx - 0.5).abs(), (fy - 0.5).abs());
    let edge = 0.5 - EDGE_FRACTION;
    if dx <= edge && dy <= edge {
        return Some(DropTarget::Center { panel });
    }
    // The nearer edge wins; ties go to the horizontal axis.
    Some(if dx >= dy {
        DropTarget::Edge { panel, axis: Axis::Horizontal, first: (fx < 0.5) != rtl }
    } else {
        DropTarget::Edge { panel, axis: Axis::Vertical, first: fy < 0.5 }
    })
}

/// Applies a drop of the tab `tab` of the pane showing `from`.
///
/// # Errors
///
/// What `move_tab` refuses, or `NoSuchPanel` when a pane is missing.
pub fn apply_drop(
    root: &LayoutNode,
    from: PanelId,
    tab: &str,
    target: DropTarget,
) -> Result<LayoutNode, LayoutError> {
    match target {
        DropTarget::Tabs { panel, index } => move_tab(root, from, tab, panel, index),
        DropTarget::Center { panel } => move_tab(root, from, tab, panel, usize::MAX),
        DropTarget::Edge { panel, axis, first } => relocate_pane(root, from, panel, axis, first),
    }
}

/// Moves the pane showing `panel` next to the pane showing `target`: a new split along `axis` at 0.5 holds the
/// moved pane (with all its tabs) first or second. The old position collapses into its sibling. Dropping a pane on
/// itself changes nothing.
///
/// # Errors
///
/// `NoSuchPanel` when either pane is missing; `LastPane` cannot happen because `target` exists elsewhere.
pub fn relocate_pane(
    root: &LayoutNode,
    panel: PanelId,
    target: PanelId,
    axis: Axis,
    first: bool,
) -> Result<LayoutNode, LayoutError> {
    if !contains(root, panel) {
        return Err(LayoutError::NoSuchPanel(panel));
    }
    if !contains(root, target) {
        return Err(LayoutError::NoSuchPanel(target));
    }
    if panel == target {
        return Ok(root.clone());
    }
    let moved = tabs_of(root, panel).ok_or(LayoutError::NoSuchPanel(panel))?;
    let target_tabs = tabs_of(root, target).ok_or(LayoutError::NoSuchPanel(target))?;
    let without = remove_pane(root, panel).ok_or(LayoutError::NoSuchPanel(panel))?;
    replace_pane(&without, target, &|| {
        let (moved_pane, kept) = (pane(panel, moved.clone()), pane(target, target_tabs.clone()));
        if first { split(axis, 0.5, moved_pane, kept) } else { split(axis, 0.5, kept, moved_pane) }
    })
    .ok_or(LayoutError::NoSuchPanel(target))
}

/// What an `Alt+Arrow` key does to a focused tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyMove {
    /// Move inside the pane to this index.
    Reorder(usize),
    /// Move to the end of this pane's tabs.
    ToPane(PanelId),
}

/// The effect of an arrow `key` with Alt held on the tab at `index` of `len` in the pane of `panel`: plain arrows
/// reorder inside the pane, with Shift the tab goes to the previous or next pane of the tree. `None` at the ends.
#[must_use]
pub fn keyboard_move(
    root: &LayoutNode,
    panel: PanelId,
    (index, len): (usize, usize),
    key: &str,
    shift: bool,
) -> Option<KeyMove> {
    let delta: isize = match key {
        "ArrowLeft" => -1,
        "ArrowRight" => 1,
        _ => return None,
    };
    if shift {
        let order = panels_in_order(root);
        let at = order.iter().position(|p| *p == panel)?;
        let to = order.get(at.checked_add_signed(delta)?)?;
        return Some(KeyMove::ToPane(*to));
    }
    let next = index.checked_add_signed(delta)?;
    (next < len).then_some(KeyMove::Reorder(next))
}

/// The value of a pane's `data-drop` attribute while a tab hovers over it (empty when it is not the target).
#[must_use]
pub fn drop_attr(hover: Option<DropTarget>, panel: PanelId) -> &'static str {
    match hover {
        Some(DropTarget::Tabs { panel: p, .. }) if p == panel => "tabs",
        Some(DropTarget::Center { panel: p }) if p == panel => "center",
        Some(DropTarget::Edge { panel: p, axis, first }) if p == panel => match (axis, first) {
            (Axis::Horizontal, true) => "edge-inline-start",
            (Axis::Horizontal, false) => "edge-inline-end",
            (Axis::Vertical, true) => "edge-block-start",
            (Axis::Vertical, false) => "edge-block-end",
        },
        _ => "",
    }
}
