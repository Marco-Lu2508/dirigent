//! Trend lines and cache hit rate (P4 PI25). Pure: the daily series is built from the heatmap cells, and the cache hit rate
//! is an integer percent computed with checked arithmetic. Tested natively.

use super::heatmap::Cell;

/// One point of a trend line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    /// Index of the day in the range, from 0.
    pub index: usize,
    /// Tokens of the day.
    pub tokens: u64,
}

/// Coordinates of a point in a `width` x `height` box, origin top-left. Integer only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plotted {
    /// Horizontal position.
    pub x: u32,
    /// Vertical position (0 is the top, the largest value).
    pub y: u32,
}

/// The series of the trend line: one point per day, in order.
#[must_use]
pub fn series(cells: &[Cell]) -> Vec<Point> {
    cells.iter().enumerate().map(|(index, c)| Point { index, tokens: c.tokens }).collect()
}

/// Maps the series into a box. An empty series or a zero maximum gives points on the baseline.
#[must_use]
pub fn plot(points: &[Point], width: u32, height: u32) -> Vec<Plotted> {
    let max = points.iter().map(|p| p.tokens).max().unwrap_or(0);
    let span = points.len().saturating_sub(1).max(1);
    points
        .iter()
        .map(|p| {
            let x = u64::try_from(p.index).unwrap_or(u64::MAX).saturating_mul(u64::from(width)) / span as u64;
            let rise = if max == 0 { 0 } else { u128::from(p.tokens) * u128::from(height) / u128::from(max) };
            let y = u128::from(height).saturating_sub(rise);
            Plotted { x: u32::try_from(x).unwrap_or(width), y: u32::try_from(y).unwrap_or(height) }
        })
        .collect()
}

/// Cache reads over all input tokens (cache reads plus input), as an integer percent rounded down.
/// `None` when there is no input at all, so an empty range never shows a rate.
///
/// # Errors
///
/// Returns `None` also when the sum overflows `u64`, which is reported as unknown rather than wrapped.
#[must_use]
pub fn cache_hit_percent(cache_read: u64, input: u64) -> Option<u8> {
    let total = cache_read.checked_add(input)?;
    if total == 0 {
        return None;
    }
    let percent = u128::from(cache_read) * 100 / u128::from(total);
    u8::try_from(percent).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(day: &str, tokens: u64) -> Cell {
        Cell { day: day.to_owned(), tokens, level: 0 }
    }

    #[test]
    fn series_keeps_day_order_and_zero_days() {
        let s = series(&[cell("2026-01-01", 5), cell("2026-01-02", 0)]);
        assert_eq!(s, vec![Point { index: 0, tokens: 5 }, Point { index: 1, tokens: 0 }]);
    }

    #[test]
    fn plot_puts_the_maximum_on_the_top_and_zero_on_the_baseline() {
        let pts = [Point { index: 0, tokens: 0 }, Point { index: 1, tokens: 10 }];
        let p = plot(&pts, 100, 50);
        assert_eq!(p[0], Plotted { x: 0, y: 50 });
        assert_eq!(p[1], Plotted { x: 100, y: 0 });
    }

    #[test]
    fn plot_of_empty_or_all_zero_stays_on_baseline() {
        assert_eq!(plot(&[], 100, 50).len(), 0);
        let p = plot(&[Point { index: 0, tokens: 0 }], 100, 50);
        assert_eq!(p[0].y, 50);
    }

    #[test]
    fn cache_hit_percent_rounds_down_and_is_none_without_input() {
        assert_eq!(cache_hit_percent(0, 0), None);
        assert_eq!(cache_hit_percent(1, 2), Some(33));
        assert_eq!(cache_hit_percent(3, 1), Some(75));
        assert_eq!(cache_hit_percent(10, 0), Some(100));
    }

    #[test]
    fn cache_hit_percent_refuses_overflow() {
        assert_eq!(cache_hit_percent(u64::MAX, 1), None);
    }
}
