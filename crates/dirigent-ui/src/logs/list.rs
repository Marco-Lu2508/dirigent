//! The virtual list of the Logs viewer. Pure part: which rows are in view for a scroll position (`windowing::compute`
//! with a fixed row height). The Leptos part renders only that window and two spacers.

use std::ops::Range;

use crate::windowing::{Window, compute};

/// Height of one log row, in CSS pixels. Every row has this height, so no measuring is needed.
pub const ROW_HEIGHT: f64 = 20.0;

/// Rows rendered beyond each edge of the viewport.
pub const LIST_OVERSCAN: usize = 10;

/// The rows to render for `count` rows at `scroll_top` in a viewport of `viewport` pixels.
#[must_use]
pub fn visible_window(count: usize, scroll_top: f64, viewport: f64) -> Window {
    let heights = vec![ROW_HEIGHT; count];
    compute(&heights, scroll_top, viewport, LIST_OVERSCAN)
}

/// The index range of rows to render. Rows outside it are replaced by the spacers of [`visible_window`].
#[must_use]
pub fn rendered_rows(count: usize, scroll_top: f64, viewport: f64) -> Range<usize> {
    visible_window(count, scroll_top, viewport).range
}

/// Formats a time in milliseconds since the Unix epoch as `HH:MM:SS.mmm` UTC. Pure; no date library is used.
#[must_use]
pub fn format_time(time_ms: i64) -> String {
    let day_ms = 86_400_000_i64;
    let within = time_ms.rem_euclid(day_ms);
    let hours = within / 3_600_000;
    let minutes = (within / 60_000) % 60;
    let seconds = (within / 1_000) % 60;
    let millis = within % 1_000;
    format!("{hours:02}:{minutes:02}:{seconds:02}.{millis:03}")
}
