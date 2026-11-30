//! Windowed rendering of long transcripts: which rows are in view and how much space the rest occupies. Pure
//! arithmetic; the browser glue measures rows and feeds their heights in.

use std::ops::Range;

/// Transcripts with more items than this are windowed; shorter ones render in full.
pub const WINDOW_THRESHOLD: usize = 200;
/// Rows rendered beyond each edge of the viewport.
pub const OVERSCAN: usize = 10;
/// Height assumed for a row that has not been measured yet, in CSS pixels.
pub const ESTIMATED_HEIGHT: f64 = 96.0;

/// The rows to render and the spacer heights that stand in for the rows above and below them.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    /// Indices of the rows to render.
    pub range: Range<usize>,
    /// Total height of the rows before `range`, in CSS pixels.
    pub top_pad: f64,
    /// Total height of the rows after `range`, in CSS pixels.
    pub bottom_pad: f64,
}

/// Computes the rows that intersect the viewport, widened by `overscan` rows on each side.
///
/// `heights[i]` is the height of row `i`. For a non-empty `heights` the range holds at least one row, and
/// `top_pad + heights[range] + bottom_pad` equals the total height.
#[must_use]
pub fn compute(heights: &[f64], scroll_top: f64, viewport: f64, overscan: usize) -> Window {
    let count = heights.len();
    if count == 0 {
        return Window { range: 0..0, top_pad: 0.0, bottom_pad: 0.0 };
    }
    // tops[i] is where row i starts; tops[count] is the total height.
    let mut tops = Vec::with_capacity(count + 1);
    let mut total = 0.0;
    tops.push(0.0);
    for height in heights {
        total += height;
        tops.push(total);
    }
    let starts = &tops[..count];
    let view_end = scroll_top + viewport;
    let first = starts.partition_point(|&top| top <= scroll_top).saturating_sub(1);
    let last = starts.partition_point(|&top| top < view_end).max(first + 1);
    let start = first.saturating_sub(overscan);
    let end = (last + overscan).min(count);
    Window { range: start..end, top_pad: tops[start], bottom_pad: total - tops[end] }
}

/// Whether a code block in item `index` can be highlighted now. A block is complete unless its message is the last
/// item of a session that is still running or waiting for permission, because only that message can still grow.
#[must_use]
pub fn block_is_complete(index: usize, item_count: usize, session_live: bool) -> bool {
    !(session_live && index + 1 == item_count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uniform(rows: usize, height: f64) -> Vec<f64> {
        vec![height; rows]
    }

    #[test]
    fn first_viewport_starts_at_the_top() {
        let w = compute(&uniform(500, 100.0), 0.0, 300.0, 0);
        assert_eq!(w.range, 0..3);
        assert_eq!(w.top_pad, 0.0);
        assert_eq!(w.bottom_pad, 49_700.0);
    }

    #[test]
    fn last_viewport_ends_at_the_last_row_without_bottom_padding() {
        let w = compute(&uniform(500, 100.0), 49_700.0, 300.0, 0);
        assert_eq!(w.range, 497..500);
        assert_eq!(w.top_pad, 49_700.0);
        assert_eq!(w.bottom_pad, 0.0);
    }

    #[test]
    fn overscan_widens_both_edges() {
        let w = compute(&uniform(500, 100.0), 0.0, 300.0, 10);
        assert_eq!(w.range, 0..13);
        assert_eq!(w.bottom_pad, 48_700.0);
        let middle = compute(&uniform(500, 100.0), 20_000.0, 300.0, 10);
        assert_eq!(middle.range, 190..213);
    }

    #[test]
    fn measured_heights_decide_which_rows_are_visible() {
        // Row 1 is 500 px tall and covers the whole viewport on its own.
        let heights = [10.0, 500.0, 10.0, 10.0, 10.0];
        let w = compute(&heights, 20.0, 100.0, 0);
        assert_eq!(w.range, 1..2);
        assert_eq!(w.top_pad, 10.0);
        assert_eq!(w.bottom_pad, 30.0);
    }

    #[test]
    fn padding_plus_rows_equals_total_height() {
        let heights = [30.0, 70.0, 40.0, 90.0, 20.0];
        let w = compute(&heights, 75.0, 50.0, 1);
        let shown: f64 = heights[w.range.clone()].iter().sum();
        assert_eq!(w.top_pad + shown + w.bottom_pad, 250.0);
    }

    #[test]
    fn empty_transcript_has_no_rows() {
        let w = compute(&[], 0.0, 300.0, OVERSCAN);
        assert_eq!(w.range, 0..0);
    }

    #[test]
    fn scroll_past_the_end_still_shows_the_last_row() {
        let w = compute(&uniform(3, 100.0), 5_000.0, 300.0, 0);
        assert_eq!(w.range, 2..3);
    }

    #[test]
    fn block_is_complete_unless_it_is_the_growing_last_message() {
        assert!(block_is_complete(0, 3, true));
        assert!(block_is_complete(2, 3, false));
        assert!(!block_is_complete(2, 3, true));
    }
}
