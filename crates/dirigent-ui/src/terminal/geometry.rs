//! Pixel geometry of the terminal viewport as pure functions: the cell under a pointer and the grid size that fits an
//! area. The browser glue measures rectangles and hands the numbers in; nothing here touches the DOM.

use dirigent_types::TermSize;

/// Smallest and largest number of cells per side the server accepts for `TERM_RESIZE`.
pub const MIN_DIM: u16 = 1;
/// See [`MIN_DIM`].
pub const MAX_DIM: u16 = 500;

/// The grid cell (row, column) under a point of the grid element.
///
/// `x` and `y` are measured from the top-start corner of the grid; `width` and `height` are the size of the whole grid
/// element, so one cell is `width / cols` by `height / rows`. Points outside the grid are clamped to its nearest cell,
/// which keeps a drag going when the pointer leaves the element. `None` when the grid has no size yet.
#[must_use]
pub fn cell_from_pixel(
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    cols: u16,
    rows: u16,
) -> Option<(usize, usize)> {
    if width.is_nan() || height.is_nan() || width <= 0.0 || height <= 0.0 || cols == 0 || rows == 0 {
        return None;
    }
    Some((index_of(y, height, rows), index_of(x, width, cols)))
}

/// Index of the cell at `pos` along an axis of `extent` pixels split into `count` cells, clamped to the axis.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Checked non-negative and clamped just below.
fn index_of(pos: f64, extent: f64, count: u16) -> usize {
    let cell = extent / f64::from(count);
    let index = (pos / cell).floor();
    if index.is_nan() || index < 0.0 {
        return 0;
    }
    (index as usize).min(usize::from(count) - 1)
}

/// The grid size (columns, rows) that fits `avail_w` by `avail_h` pixels when one cell is `cell_w` by `cell_h`. The
/// result is clamped to the server's 1 to 500 range. `None` when any number is not positive (the element is hidden).
#[must_use]
pub fn fit_size(avail_w: f64, avail_h: f64, cell_w: f64, cell_h: f64) -> Option<TermSize> {
    let positive = |v: f64| !v.is_nan() && v > 0.0;
    if !(positive(avail_w) && positive(avail_h) && positive(cell_w) && positive(cell_h)) {
        return None;
    }
    Some(TermSize { cols: count_of(avail_w / cell_w), rows: count_of(avail_h / cell_h) })
}

/// Whole cells in a fractional count, clamped to the allowed range.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Clamped to 1..=500 first.
fn count_of(value: f64) -> u16 {
    value.floor().clamp(f64::from(MIN_DIM), f64::from(MAX_DIM)) as u16
}
