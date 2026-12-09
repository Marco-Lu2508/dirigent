//! PFL6 acceptance tests: the theme catalogue, the generated CSS, the value grammar and the WCAG contrast of every theme
//! (P5 look plan, PFL6 and D7, D8).
//!
//! The catalogue and the CSS generator are included by path, as the i18n tests include their module: they are pure and
//! run natively, while the rest of `dirigent-ui` needs the browser.

#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/theme/catalog.rs"]
mod catalog;
#[path = "../src/theme/css.rs"]
mod css;

use catalog::{THEMES, TOKEN_NAMES, Theme};
use css::{CssError, style_text, system_block, theme_block, valid_colour, valid_motion, valid_name};

/// Declarations of one generated block, as `(token, value)` pairs, in order.
fn declarations(block: &str) -> Vec<(String, String)> {
    block
        .lines()
        .filter_map(|line| line.trim().strip_prefix("--"))
        .filter_map(|rest| rest.split_once(": "))
        .map(|(name, value)| (name.to_owned(), value.trim_end_matches(';').to_owned()))
        .collect()
}

/// Position of a token in the value table of a theme.
fn token_index(name: &str) -> Option<usize> {
    TOKEN_NAMES.iter().position(|token| *token == name)
}

fn find_theme(name: &str) -> &'static Theme {
    THEMES.iter().find(|theme| theme.name == name).expect("theme is in the catalogue")
}

/// Acceptance 1: the `dark` block has each token exactly once, with the value of the dark table.
#[test]
fn dark_block_has_each_token_once_with_dark_values() {
    let dark = find_theme("dark");
    let block = theme_block(dark).expect("dark is a valid theme");
    let decls = declarations(&block);
    // Catalogue tokens plus the two derived aliases (`--on-accent`, `--warn`) the generator appends.
    assert_eq!(decls.len(), TOKEN_NAMES.len() + 2, "{block}");
    for name in TOKEN_NAMES {
        let count = decls.iter().filter(|(token, _)| token == name).count();
        assert_eq!(count, 1, "token {name} appears {count} times");
        let value = &decls.iter().find(|(token, _)| token == name).expect("present").1;
        assert_eq!(value, dark.values[token_index(name).expect("known")], "token {name}");
    }
}

/// Acceptance 2: every catalogue theme gives one block with the same token names in the same order.
#[test]
fn every_theme_block_has_the_same_token_names() {
    let mut expected: Vec<&str> = TOKEN_NAMES.to_vec();
    expected.push("on-accent");
    expected.push("warn");
    assert_eq!(THEMES.len(), 14);
    for theme in THEMES {
        let block = theme_block(&theme).expect("catalogue theme is valid");
        let names: Vec<String> = declarations(&block).into_iter().map(|(name, _)| name).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        assert_eq!(names, expected, "theme {}", theme.name);
        assert!(block.starts_with(&format!("[data-theme=\"{}\"] {{", theme.name)), "{block}");
    }
}

/// Acceptance 3: `system` contains the `prefers-color-scheme` query and the dark table inside it.
#[test]
fn system_block_uses_prefers_color_scheme() {
    let block = system_block().expect("system is valid");
    assert!(block.contains("@media (prefers-color-scheme: dark)"), "{block}");
    let (before, inside) = block.split_once("@media (prefers-color-scheme: dark)").expect("query present");
    assert!(before.contains("--bg: #f7f8fb;"), "light default is outside the query");
    assert!(inside.contains("--bg: #0f1115;"), "dark table is inside the query");
}

/// Combined output: one `<style>` text holds 14 theme blocks and the `system` rule, and it is deterministic.
#[test]
fn style_text_is_complete_and_deterministic() {
    let first = style_text().expect("catalogue is valid");
    let second = style_text().expect("catalogue is valid");
    assert_eq!(first, second);
    // 14 theme blocks, plus the `system` rule, which names its selector twice (light default and dark in the query).
    assert_eq!(first.matches("[data-theme=\"").count(), 16);
    assert_eq!(first.matches("[data-theme=\"system\"]").count(), 2);
}

/// Committed expected output: the generated blocks of `light` and `dark` match the fixture files exactly.
#[test]
fn generated_light_and_dark_match_fixtures() {
    let light = theme_block(find_theme("light")).expect("valid");
    let dark = theme_block(find_theme("dark")).expect("valid");
    assert_eq!(light, include_str!("fixtures/theme-light.css"));
    assert_eq!(dark, include_str!("fixtures/theme-dark.css"));
}

/// Hostile values are refused before any CSS is produced. Each row is a value that must not reach the stylesheet.
#[test]
fn hostile_colours_are_refused() {
    let hostile = [
        "#fff; }body{display:none}",
        "red",
        "#ffffff;--x:1",
        "url(https://evil.example/a.png)",
        "expression(alert(1))",
        "@import url(x)",
        "#ff\\0000",
        "#fffffff",
        "#gggggg",
        "",
    ];
    for value in hostile {
        assert!(!valid_colour(value), "colour {value:?} must be refused");
        let mut bad = *find_theme("dark");
        bad.values[0] = value;
        assert_eq!(theme_block(&bad), Err(CssError::Value { token: "bg" }), "value {value:?}");
    }
}

#[test]
fn hostile_motion_values_are_refused() {
    for value in ["0.2s; }", "0s!important", "url(x)", "1e3s", "-1s", "s", ".2s", "1.2.3s", "0.2"] {
        assert!(!valid_motion(value), "motion {value:?} must be refused");
    }
    assert!(valid_motion("0s") && valid_motion("0.2s") && valid_motion("150ms"));
}

#[test]
fn hostile_theme_names_are_refused() {
    let names = ["dark}body{", "Dark", "-dark", "dark;x", "a\\b", "@import", "", "dark name", "ünicode"];
    for name in names {
        assert!(!valid_name(name), "name {name:?} must be refused");
        let mut bad = *find_theme("dark");
        bad.name = Box::leak(name.to_owned().into_boxed_str());
        assert_eq!(theme_block(&bad), Err(CssError::Name), "name {name:?}");
    }
    assert!(valid_name("solarized-dark") && valid_name("catppuccin-latte"));
}

/// Relative luminance per WCAG 2.x.
fn luminance(hex: &str) -> f64 {
    let value = u32::from_str_radix(hex.trim_start_matches('#'), 16).expect("hex colour");
    let channel = |shift: u32| {
        let c = f64::from((value >> shift) & 0xff) / 255.0;
        if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
}

fn contrast(a: &str, b: &str) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// D8: text at 4.5:1 for `text` and `muted` on `bg` and `surface`; `accent` on `bg` at 3:1; `border` on `surface` at 3:1.
#[test]
fn every_theme_meets_the_wcag_thresholds() {
    for theme in THEMES {
        let v = |name: &str| theme.values[token_index(name).expect("known")];
        for fg in ["text", "muted"] {
            for bg in ["bg", "surface"] {
                let ratio = contrast(v(fg), v(bg));
                assert!(ratio >= 4.5, "{}: {fg} {} on {bg} {} is {ratio:.2}:1", theme.name, v(fg), v(bg));
            }
        }
        let ratio = contrast(v("accent"), v("bg"));
        assert!(ratio >= 3.0, "{}: accent on bg is {ratio:.2}:1", theme.name);
        let ratio = contrast(v("border"), v("surface"));
        assert!(ratio >= 3.0, "{}: border on surface is {ratio:.2}:1", theme.name);
        // The derived `--on-accent` text colour must be legible on the accent fill at 4.5:1.
        let block = theme_block(&theme).expect("valid theme");
        let on_accent = declarations(&block)
            .iter()
            .find(|(name, _)| name == "on-accent")
            .map(|(_, value)| value.clone())
            .expect("derived on-accent is generated");
        let ratio = contrast(&on_accent, v("accent"));
        assert!(
            ratio >= 4.5,
            "{}: on-accent {on_accent} on accent {} is {ratio:.2}:1",
            theme.name,
            v("accent")
        );
        let warn = declarations(&block)
            .iter()
            .find(|(name, _)| name == "warn")
            .map(|(_, value)| value.clone())
            .expect("derived warn is generated");
        assert_eq!(warn, v("tok-number"), "{}: warn aliases tok-number", theme.name);
    }
}
