//! CSS generation for the theme catalogue (P5 look, D7).
//!
//! Every value that reaches the stylesheet is checked against a strict grammar first: a colour is `#rrggbb`, a time
//! is digits with `s` or `ms`, and a theme name is lowercase letters, digits and `-`. Nothing else is written, so a
//! catalogue entry cannot close a block, start an at-rule or add a declaration.

use std::fmt::Write as _;

use super::catalog::{THEMES, TOKEN_NAMES, Theme};

/// Why a theme could not be turned into CSS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CssError {
    /// The theme name is not a safe selector name.
    Name,
    /// The value of the named token does not match its grammar.
    Value {
        /// Token whose value was rejected.
        token: &'static str,
    },
}

/// Longest accepted theme name.
const NAME_MAX: usize = 32;

/// Whether `name` is a safe theme name: 1 to 32 characters of `a-z`, `0-9` and `-`, starting with a letter.
#[must_use]
pub fn valid_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= NAME_MAX
        && bytes[0].is_ascii_lowercase()
        && bytes.iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

/// Whether `value` is a colour in the form `#rrggbb`.
#[must_use]
pub fn valid_colour(value: &str) -> bool {
    value.len() == 7 && value.starts_with('#') && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// Whether `value` is a time such as `0.2s` or `150ms`: digits with at most one dot, then `s` or `ms`.
#[must_use]
pub fn valid_motion(value: &str) -> bool {
    let number = value.strip_suffix("ms").or_else(|| value.strip_suffix('s')).unwrap_or("");
    let starts_with_digit = number.as_bytes().first().is_some_and(u8::is_ascii_digit);
    starts_with_digit
        && number.len() <= 8
        && number.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && number.bytes().filter(|b| *b == b'.').count() <= 1
}

/// Checks the name and every token value of `theme`.
fn check(theme: &Theme) -> Result<(), CssError> {
    if !valid_name(theme.name) {
        return Err(CssError::Name);
    }
    for (token, value) in TOKEN_NAMES.iter().zip(theme.values.iter()) {
        let ok = if *token == "motion" { valid_motion(value) } else { valid_colour(value) };
        if !ok {
            return Err(CssError::Value { token });
        }
    }
    Ok(())
}

/// Relative luminance (WCAG 2.x) of a `#rrggbb` colour: the same maths the theme tests use.
fn luminance(hex: &str) -> f64 {
    let channel = |range: std::ops::Range<usize>| {
        let value = f64::from(u8::from_str_radix(&hex[range], 16).unwrap_or(0)) / 255.0;
        if value <= 0.03928 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * channel(1..3) + 0.7152 * channel(3..5) + 0.0722 * channel(5..7)
}

/// The readable text colour on the accent fill: white or black, whichever contrasts more (the crossover
/// luminance is `sqrt(1.05 * 0.05) - 0.05`). Derived per theme so primary buttons stay legible in every
/// palette instead of taking the page background as their text colour.
fn on_accent(accent: &str) -> &'static str {
    if luminance(accent) < 0.179_129 { "#ffffff" } else { "#000000" }
}

/// The catalogue value of `token` in `theme`, for the derived aliases below.
fn token_value<'a>(theme: &'a Theme, token: &str) -> Option<&'a str> {
    TOKEN_NAMES.iter().position(|name| *name == token).map(|index| theme.values[index])
}

/// One declaration block: `selector { --token: value; ... }`, one declaration per line, in token order,
/// followed by the two derived aliases: `--on-accent` (legible text on the accent fill) and `--warn`
/// (the warning hue the stylesheets already reference with a fallback; here it is defined for every theme).
fn block(selector: &str, theme: &Theme) -> String {
    let mut out = format!("{selector} {{\n");
    for (token, value) in TOKEN_NAMES.iter().zip(theme.values.iter()) {
        let _ = writeln!(out, "  --{token}: {value};");
    }
    if let Some(accent) = token_value(theme, "accent") {
        let _ = writeln!(out, "  --on-accent: {};", on_accent(accent));
    }
    if let Some(warn) = token_value(theme, "tok-number") {
        let _ = writeln!(out, "  --warn: {warn};");
    }
    out.push_str("}\n");
    out
}

/// The block of one catalogue theme, selected by `[data-theme="<name>"]`.
///
/// # Errors
///
/// Returns [`CssError`] when the name or a value fails its grammar.
pub fn theme_block(theme: &Theme) -> Result<String, CssError> {
    check(theme)?;
    Ok(block(&format!("[data-theme=\"{}\"]", theme.name), theme))
}

/// The `system` rule: the light table by default, and the dark table under `prefers-color-scheme: dark`.
///
/// # Errors
///
/// Returns [`CssError`] when the light or dark table fails its grammar.
pub fn system_block() -> Result<String, CssError> {
    let (light, dark) = (&THEMES[0], &THEMES[1]);
    check(light)?;
    check(dark)?;
    let selector = "[data-theme=\"system\"]";
    let mut out = block(selector, light);
    out.push_str("@media (prefers-color-scheme: dark) {\n");
    for line in block(selector, dark).lines() {
        let _ = writeln!(out, "  {line}");
    }
    out.push_str("}\n");
    Ok(out)
}

/// The full text of the `<style id="dirigent-theme">` element: every catalogue theme, then `system`.
///
/// # Errors
///
/// Returns [`CssError`] when any catalogue entry fails its grammar.
pub fn style_text() -> Result<String, CssError> {
    let mut out = String::new();
    for theme in &THEMES {
        out.push_str(&theme_block(theme)?);
    }
    out.push_str(&system_block()?);
    Ok(out)
}
