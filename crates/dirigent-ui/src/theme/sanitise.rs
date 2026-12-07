//! Not mounted in the UI yet: the settings pane that calls these is a later step, so the items are unused in the bin.
#![allow(dead_code)]
//! Custom CSS sanitiser (P5 look, PFL8, D10). The input is untrusted CSS pasted from the web.
//!
//! The sanitiser first refuses any input that contains a forbidden construct as a raw token (escapes, comments,
//! at-rules, `url(`, `expression(`, `behavior`, `-moz-binding`, `</style`, non-ASCII). Then it parses the text into
//! rules of `selector { property: value; ... }`, checks each part against the allow-list grammar in
//! `sanitise_grammar.rs`, and writes the output again from the parse tree. Nothing reaches the output unless it was
//! parsed and accepted, and every accepted selector is written under [`SCOPE_CLASS`].

use super::sanitise_grammar::{PROPERTIES, VALUE_MAX, parse_selector, parse_value};

/// The class every accepted rule is written under; the UI puts it on the page root so custom rules cannot reach the
/// application chrome outside it.
pub const SCOPE_CLASS: &str = ".dirigent-custom";
/// Largest input accepted, in bytes.
pub const INPUT_MAX: usize = 64 * 1024;
/// Most rules in one stylesheet.
pub const RULES_MAX: usize = 256;

/// Why a stylesheet was refused. The variant names the construct; the input is never echoed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SanitiseError {
    /// The input is longer than [`INPUT_MAX`], or holds more than [`RULES_MAX`] rules.
    TooLarge,
    /// The input contains a byte that is not printable ASCII, a space, a tab or a newline.
    NonAscii,
    /// An `@import` rule.
    Import,
    /// A `url(` token, in any spelling.
    Url,
    /// An `expression(` value.
    Expression,
    /// A `behavior` declaration or token.
    Behavior,
    /// A `-moz-binding` declaration or token.
    Binding,
    /// A `</style` sequence that could close the host element.
    StyleClose,
    /// A backslash escape.
    Escape,
    /// A comment, or a sequence that starts one.
    Comment,
    /// Any other at-rule (`@font-face`, `@media`, ...).
    AtRule,
    /// Braces that do not pair up, or a nested block.
    Brace,
    /// A selector outside the grammar.
    Selector,
    /// A property outside [`PROPERTIES`] or a custom property.
    Property,
    /// A value outside the grammar.
    Value,
    /// A declaration without a colon, or an empty declaration name.
    Declaration,
}

/// Sanitises a stylesheet: returns the canonical text, scoped under [`SCOPE_CLASS`], or the reason it was refused.
///
/// # Errors
///
/// Returns the [`SanitiseError`] variant of the first construct outside the allow-list.
pub fn sanitise(src: &str) -> Result<String, SanitiseError> {
    if src.len() > INPUT_MAX {
        return Err(SanitiseError::TooLarge);
    }
    refuse_raw_tokens(src)?;
    let rules = parse_rules(src)?;
    Ok(write_rules(&rules))
}

/// One accepted rule: the canonical selector and its declarations as `(property, value)` pairs.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Rule {
    selector: String,
    declarations: Vec<(&'static str, String)>,
}

/// Refuses the raw tokens that no rule may contain, checked on the lowercased text with all whitespace removed so
/// that `u r l (` and `U\x72l(` style spacing cannot slip past.
fn refuse_raw_tokens(src: &str) -> Result<(), SanitiseError> {
    if !src.bytes().all(|b| {
        b.is_ascii() && (b.is_ascii_graphic() || b == b' ' || b == b'\t' || b == b'\n' || b == b'\r')
    }) {
        return Err(SanitiseError::NonAscii);
    }
    if src.contains('\\') {
        return Err(SanitiseError::Escape);
    }
    if src.contains("/*") || src.contains("*/") || src.contains("<!--") || src.contains("-->") {
        return Err(SanitiseError::Comment);
    }
    let lower = src.to_ascii_lowercase();
    let squashed: String = lower.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if lower.contains("</style") || squashed.contains("</style") {
        return Err(SanitiseError::StyleClose);
    }
    if squashed.contains("@import") {
        return Err(SanitiseError::Import);
    }
    if squashed.contains("url(") {
        return Err(SanitiseError::Url);
    }
    if squashed.contains("expression(") {
        return Err(SanitiseError::Expression);
    }
    if squashed.contains("behavior") {
        return Err(SanitiseError::Behavior);
    }
    if squashed.contains("-moz-binding") {
        return Err(SanitiseError::Binding);
    }
    if src.contains('@') {
        return Err(SanitiseError::AtRule);
    }
    Ok(())
}

/// Splits the text into rules: a prelude, `{`, a block without braces, `}`. Any other shape is refused.
fn parse_rules(src: &str) -> Result<Vec<Rule>, SanitiseError> {
    let mut rules = Vec::new();
    let mut rest = src;
    loop {
        let (prelude, after) = match rest.find(['{', '}']) {
            Some(index) => (&rest[..index], &rest[index..]),
            None if rest.trim().is_empty() => break,
            None => return Err(SanitiseError::Brace),
        };
        if !after.starts_with('{') {
            // A stray `}` with nothing before it is a brace error, as is one in the prelude.
            return Err(SanitiseError::Brace);
        }
        if prelude.contains('}') {
            return Err(SanitiseError::Brace);
        }
        let close = after.find('}').ok_or(SanitiseError::Brace)?;
        let body = &after[1..close];
        if body.contains('{') {
            return Err(SanitiseError::Brace);
        }
        if rules.len() == RULES_MAX {
            return Err(SanitiseError::TooLarge);
        }
        let selector = parse_selector(prelude.trim()).ok_or(SanitiseError::Selector)?;
        rules.push(Rule { selector, declarations: parse_declarations(body)? });
        rest = &after[close + 1..];
    }
    Ok(rules)
}

/// Parses the `name: value;` list of one block. An empty block is accepted and writes nothing.
fn parse_declarations(body: &str) -> Result<Vec<(&'static str, String)>, SanitiseError> {
    let mut out = Vec::new();
    for part in body.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (name, value) = part.split_once(':').ok_or(SanitiseError::Declaration)?;
        let name = name.trim().to_ascii_lowercase();
        if name.is_empty() {
            return Err(SanitiseError::Declaration);
        }
        let property = PROPERTIES.iter().find(|p| **p == name).copied().ok_or(SanitiseError::Property)?;
        if value.len() > VALUE_MAX {
            return Err(SanitiseError::Value);
        }
        let value = parse_value(value.trim()).ok_or(SanitiseError::Value)?;
        out.push((property, value));
    }
    Ok(out)
}

/// Writes the accepted rules in canonical form, one declaration per line. Each selector is prefixed by the scope
/// class. Rules with no declarations are dropped.
fn write_rules(rules: &[Rule]) -> String {
    let mut out = String::new();
    for rule in rules.iter().filter(|r| !r.declarations.is_empty()) {
        out.push_str(SCOPE_CLASS);
        out.push(' ');
        out.push_str(&rule.selector);
        out.push_str(" {\n");
        for (property, value) in &rule.declarations {
            out.push_str("  ");
            out.push_str(property);
            out.push_str(": ");
            out.push_str(value);
            out.push_str(";\n");
        }
        out.push_str("}\n");
    }
    out
}
