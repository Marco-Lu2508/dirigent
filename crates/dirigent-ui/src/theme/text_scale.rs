//! Text size (P5 look, decision D12). The root font size is one value in percent, clamped to the accepted range
//! `TEXT_PERCENT_MIN..=TEXT_PERCENT_MAX` from `dirigent-types`, and written to `<html>` as `font-size`.
//!
//! Pure functions only; `mod.rs` writes the result to the DOM.

use dirigent_types::{TEXT_PERCENT_MAX, TEXT_PERCENT_MIN};

/// The `font-size` value of the root element for `percent`, clamped to the accepted range: `130` gives `130%`.
#[must_use]
pub fn root_font_size(percent: u32) -> String {
    let clamped = percent.clamp(u32::from(TEXT_PERCENT_MIN), u32::from(TEXT_PERCENT_MAX));
    format!("{clamped}%")
}
