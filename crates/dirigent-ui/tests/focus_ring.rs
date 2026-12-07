//! PFL9 accessibility checks: focus-ring contrast per theme (WCAG 2.2 SC 1.4.11, 3:1 against adjacent colours) and a
//! checker over `style/*.css` that every interactive selector has a `:focus-visible` rule.

#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/theme/catalog.rs"]
mod catalog;

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use catalog::{THEMES, TOKEN_NAMES};

/// Value of a named token in a theme.
fn token(theme: &catalog::Theme, name: &str) -> &'static str {
    let index = TOKEN_NAMES.iter().position(|t| *t == name).expect("known token");
    theme.values[index]
}

/// Relative luminance per WCAG 2.x (`#rrggbb`).
fn luminance(hex: &str) -> f64 {
    let channel = |range: std::ops::Range<usize>| {
        let value = f64::from(u8::from_str_radix(&hex[range], 16).expect("hex")) / 255.0;
        if value <= 0.03928 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * channel(1..3) + 0.7152 * channel(3..5) + 0.0722 * channel(5..7)
}

/// WCAG contrast ratio between two `#rrggbb` colours.
fn contrast(a: &str, b: &str) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

// Focus ring: the accent outline must reach 3:1 against the page and the surface of every theme.
#[test]
fn focus_ring_meets_3_to_1_in_every_theme() {
    for theme in THEMES {
        let accent = token(&theme, "accent");
        for background in ["bg", "surface"] {
            let other = token(&theme, background);
            let ratio = contrast(accent, other);
            assert!(
                ratio >= 3.0,
                "{}: focus ring {accent} on {background} {other} is {ratio:.2}:1",
                theme.name
            );
        }
    }
}

/// Element names whose focus must be visible.
const INTERACTIVE: [&str; 5] = ["button", "input", "select", "textarea", "summary"];

/// Strips `/* ... */` comments.
fn strip_comments(source: &str) -> String {
    let mut out = String::new();
    let mut rest = source;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = rest[start..].find("*/").map_or("", |end| &rest[start + end + 2..]);
    }
    out.push_str(rest);
    out
}

/// Every selector of a stylesheet, split at commas. At-rule preludes are skipped.
fn selectors(css: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut boundary = 0;
    for (index, ch) in css.char_indices() {
        if ch == '{' || ch == '}' {
            if ch == '{' {
                let prelude = css[boundary..index].trim();
                if !prelude.starts_with('@') {
                    out.extend(prelude.split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()));
                }
            }
            boundary = index + 1;
        }
    }
    out
}

/// Element names and class names of a compound selector.
fn parts(selector: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut elements = BTreeSet::new();
    let mut classes = BTreeSet::new();
    for word in selector.split(|c: char| c.is_whitespace() || c == '>' || c == '+' || c == '~') {
        let word = word.split(':').next().unwrap_or("");
        if let Some(class) = word.split('.').nth(1) {
            classes.insert(
                class
                    .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
                    .next()
                    .unwrap_or("")
                    .to_owned(),
            );
        }
        let element = word.split(['.', '[', '#']).next().unwrap_or("");
        if !element.is_empty() {
            elements.insert(element.to_owned());
        }
    }
    (elements, classes)
}

/// Stylesheets of `style/`, comments stripped.
fn stylesheets() -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("style");
    let mut out = Vec::new();
    for entry in fs::read_dir(&dir).expect("style dir") {
        let path = entry.expect("entry").path();
        if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("css")) {
            let text = fs::read_to_string(&path).expect("read css");
            out.push((
                path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                strip_comments(&text),
            ));
        }
    }
    out.sort();
    out
}

/// Checker: every selector whose subject is an interactive element must be covered by a `:focus-visible` selector
/// that names the same element or one of its classes. Returns the uncovered selectors as `file: selector`.
fn uncovered_interactive(files: &[(String, String)]) -> Vec<String> {
    let mut focused_elements = BTreeSet::new();
    let mut focused_classes = BTreeSet::new();
    let mut all = Vec::new();
    for (file, css) in files {
        for selector in selectors(css) {
            if selector.contains(":focus-visible") {
                let (elements, classes) = parts(&selector);
                focused_elements.extend(elements);
                focused_classes.extend(classes);
            } else {
                all.push((file.clone(), selector));
            }
        }
    }
    let mut missing = Vec::new();
    for (file, selector) in all {
        let subject = selector.split_whitespace().last().unwrap_or("");
        let (elements, classes) = parts(subject);
        let interactive = elements.iter().any(|e| INTERACTIVE.contains(&e.as_str()));
        if !interactive {
            continue;
        }
        let covered = elements.iter().any(|e| focused_elements.contains(e))
            || classes.iter().any(|c| focused_classes.contains(c));
        if !covered {
            missing.push(format!("{file}: {selector}"));
        }
    }
    missing
}

#[test]
fn every_interactive_selector_has_a_focus_visible_rule() {
    let files = stylesheets();
    let missing = uncovered_interactive(&files);
    assert!(
        missing.is_empty(),
        "interactive selectors without a :focus-visible rule:\n{}",
        missing.join("\n")
    );
}

#[test]
fn checker_flags_an_interactive_selector_without_focus_rule() {
    let files = vec![(
        "a.css".to_owned(),
        ".x button { color: red; }\n.y:focus-visible { outline: 1px; }".to_owned(),
    )];
    let missing = uncovered_interactive(&files);
    assert_eq!(missing, vec!["a.css: .x button".to_owned()]);
}
