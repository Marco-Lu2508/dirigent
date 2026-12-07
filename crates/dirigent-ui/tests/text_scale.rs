//! PFL9 acceptance tests: text size (P5 look plan, D12). The pure functions are included by path and run natively.

#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/theme/text_scale.rs"]
mod text_scale;

use dirigent_types::{CORNER_RADIUS_MAX, TEXT_PERCENT_MAX, TEXT_PERCENT_MIN};
use text_scale::root_font_size;

// Acceptance 3: `text_percent = 130` gives a root `font-size` of `130%`. The value is asserted, not a pixel result.
#[test]
fn text_percent_130_gives_root_font_size_130_percent() {
    assert_eq!(root_font_size(130), "130%");
}

#[test]
fn text_percent_is_clamped_to_the_accepted_range() {
    assert_eq!(root_font_size(10), format!("{TEXT_PERCENT_MIN}%"));
    assert_eq!(root_font_size(250), format!("{TEXT_PERCENT_MAX}%"));
    assert_eq!(root_font_size(100), "100%");
}

// Acceptance 4: `corner_radius = 17` is refused. The refusal itself is the server bound checked by PFL7
// (crates/dirigent-server/tests/appearance.rs); this native test pins the bound the server uses.
#[test]
fn corner_radius_17_is_above_the_accepted_maximum() {
    assert_eq!(CORNER_RADIUS_MAX, 16);
}
