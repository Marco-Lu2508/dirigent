//! Virtualised session table (P4 PI25, ARCHITECTURE section 5): computes the visible row window from the scroll position,
//! the viewport and the overscan. Only that window is rendered. Pure, tested natively.
//!
//! Not rendered yet: the pane has no per-session table, so these functions are exercised by tests only (UI wiring follow-up).
#![allow(dead_code)]

/// Rows rendered above and below the viewport.
pub const OVERSCAN: usize = 5;

/// The rows to render: `start..end`, indexes into the full list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    /// First rendered row.
    pub start: usize,
    /// One past the last rendered row.
    pub end: usize,
}

impl Window {
    /// Number of rendered rows.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.end - self.start
    }

    /// True when no row is rendered.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.end == self.start
    }
}

/// The window of rows visible at `scroll_px` in a viewport of `viewport_px`, each row `row_px` high, plus overscan.
/// A zero row height renders nothing rather than dividing by zero.
#[must_use]
pub fn window(total: usize, scroll_px: u64, viewport_px: u64, row_px: u64) -> Window {
    if total == 0 || row_px == 0 {
        return Window { start: 0, end: 0 };
    }
    let first = usize::try_from(scroll_px / row_px).unwrap_or(usize::MAX);
    let visible = usize::try_from(viewport_px.div_ceil(row_px)).unwrap_or(usize::MAX);
    let start = first.saturating_sub(OVERSCAN).min(total);
    let end = first.saturating_add(visible).saturating_add(OVERSCAN).min(total);
    Window { start, end: end.max(start) }
}

/// Total height of the scroll area, so the scrollbar matches the full list.
#[must_use]
pub fn content_height(total: usize, row_px: u64) -> u64 {
    u64::try_from(total).unwrap_or(u64::MAX).saturating_mul(row_px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_thousand_rows_render_no_more_than_viewport_plus_overscan() {
        // 600 px viewport, 30 px rows: 20 visible rows, so at most 20 + 2 * OVERSCAN rendered.
        for scroll in [0_u64, 300, 30_000, 59_970] {
            let w = window(2_000, scroll, 600, 30);
            assert!(w.len() <= 20 + 2 * OVERSCAN, "scroll {scroll}: {} rows", w.len());
        }
    }

    #[test]
    fn window_at_top_and_bottom_is_clamped() {
        let top = window(2_000, 0, 600, 30);
        assert_eq!(top.start, 0);
        let bottom = window(2_000, 60_000 + 10_000, 600, 30);
        // A scroll far past the end clamps to an empty window at the end, not to rows that do not exist.
        assert_eq!(bottom.end, 2_000);
        assert_eq!(bottom.start, 2_000);
        assert!(bottom.is_empty());
    }

    #[test]
    fn empty_list_and_zero_row_height_render_nothing() {
        assert!(window(0, 0, 600, 30).is_empty());
        assert!(window(10, 0, 600, 0).is_empty());
    }

    #[test]
    fn content_height_is_total_times_row() {
        assert_eq!(content_height(2_000, 30), 60_000);
        assert_eq!(content_height(usize::MAX, u64::MAX), u64::MAX);
    }
}
