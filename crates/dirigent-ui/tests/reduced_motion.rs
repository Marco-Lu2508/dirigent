//! PFL9 acceptance tests: reduced motion (P5 look plan, D9). The pure functions are included by path and run natively;
//! the DOM part is in `theme/mod.rs` and only compiles for the browser.

#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/theme/catalog.rs"]
mod catalog;
#[path = "../src/theme/motion.rs"]
mod motion;

use catalog::THEMES;
use motion::{effective_reduced, motion_for};

const MAIN_CSS: &str = include_str!("../style/main.css");

// Acceptance 1: reduced motion on (setting), every theme: `--motion` is `0s`.
#[test]
fn reduced_motion_setting_gives_zero_motion_for_every_theme() {
    let reduced = effective_reduced(true, false);
    assert!(reduced);
    for theme in THEMES {
        assert_eq!(motion_for(theme.name, reduced), "0s", "theme {}", theme.name);
    }
}

// Acceptance 2: reduced motion off, neither setting nor OS preference: `--motion` is the theme default.
#[test]
fn reduced_motion_off_gives_the_theme_default() {
    let reduced = effective_reduced(false, false);
    assert!(!reduced);
    for theme in THEMES {
        assert_eq!(
            motion_for(theme.name, reduced),
            theme.values[theme.values.len() - 1],
            "theme {}",
            theme.name
        );
    }
}

// Acceptance 5 (break check): the OS preference alone must reduce motion; with the media query removed from
// `main.css` the OS path has no CSS fallback, and this test together with the next one fails.
#[test]
fn os_preference_alone_reduces_motion() {
    let reduced = effective_reduced(false, true);
    assert!(reduced);
    assert_eq!(motion_for("light", reduced), "0s");
}

#[test]
fn main_css_has_the_reduced_motion_media_block() {
    let start = MAIN_CSS.find("@media (prefers-reduced-motion: reduce)").expect("media query in main.css");
    let block = &MAIN_CSS[start..];
    let end = block.find("\n}").map_or(block.len(), |pos| pos + 2);
    assert!(block[..end].contains("--motion: 0s !important;"), "block: {}", &block[..end]);
}
