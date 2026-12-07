//! Culling of board items (P4 PB14): the indices of the items whose rectangle intersects the viewport grown by a margin.
//! Pure: no DOM, tested natively in `tests/canvas_ui.rs` and timed in `tests/canvas_bench.rs`.

use dirigent_types::Rect;

/// Margin around the viewport, in board units, so items just outside the edge are not popped in while panning.
pub const CULL_MARGIN: f64 = 128.0;

/// Whether every field of the rectangle is finite and its width and height are not negative.
#[must_use]
pub fn rect_is_valid(r: &Rect) -> bool {
    r.x.is_finite() && r.y.is_finite() && r.w.is_finite() && r.h.is_finite() && r.w >= 0.0 && r.h >= 0.0
}

/// Returns the indices, in ascending order, of the rectangles that intersect `view` grown by `margin` on every side.
/// Invalid rectangles are never returned. A non-finite view or margin, or a negative margin, returns nothing.
#[must_use]
pub fn cull(rects: &[Rect], view: &Rect, margin: f64) -> Vec<usize> {
    if !rect_is_valid(view) || !margin.is_finite() || margin < 0.0 {
        return Vec::new();
    }
    let left = view.x - margin;
    let top = view.y - margin;
    let right = view.x + view.w + margin;
    let bottom = view.y + view.h + margin;
    rects
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            rect_is_valid(r) && r.x <= right && r.x + r.w >= left && r.y <= bottom && r.y + r.h >= top
        })
        .map(|(index, _)| index)
        .collect()
}

/// The board-unit rectangle of the screen viewport `width` x `height` under a camera with `tx`, `ty` and `scale`.
/// `None` when a value is non-finite or the scale is not positive.
#[must_use]
pub fn viewport_world(tx: f64, ty: f64, scale: f64, width: f64, height: f64) -> Option<Rect> {
    let finite = [tx, ty, scale, width, height].iter().all(|v| v.is_finite());
    if !finite || scale <= 0.0 || width < 0.0 || height < 0.0 {
        return None;
    }
    Some(Rect { x: -tx / scale, y: -ty / scale, w: width / scale, h: height / scale })
}
