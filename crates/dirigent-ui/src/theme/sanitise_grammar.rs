//! Not mounted in the UI yet: the settings pane that calls these is a later step, so the items are unused in the bin.
#![allow(dead_code)]
//! Grammar of the custom CSS sanitiser (P5 look, PFL8, D10): the selector, property and value rules.
//!
//! Everything here is an allow-list. A selector is one or more compounds (an optional lowercase tag, then `.class`
//! names) separated by a space or `>`. A property is one name of [`PROPERTIES`]. A value is a list of keywords,
//! colours, lengths, plain numbers and the four colour functions with numeric arguments. There is no string, no URL,
//! no escape and no custom property, so nothing outside this grammar can be written to the output.

/// Longest accepted identifier (a tag or a class name), in bytes.
pub const IDENT_MAX: usize = 64;
/// Longest accepted selector, in bytes.
pub const SELECTOR_MAX: usize = 256;
/// Longest accepted value, in bytes.
pub const VALUE_MAX: usize = 128;
/// Most tokens in one value.
pub const VALUE_TOKENS_MAX: usize = 16;

/// The properties the sanitiser keeps. A custom property (`--name`) is never in this list.
pub const PROPERTIES: &[&str] = &[
    "background-color",
    "border-color",
    "border-radius",
    "color",
    "font-size",
    "font-style",
    "font-weight",
    "letter-spacing",
    "line-height",
    "margin",
    "margin-block",
    "margin-inline",
    "max-width",
    "opacity",
    "padding",
    "padding-block",
    "padding-inline",
    "text-align",
    "text-decoration-line",
];

/// Keywords a value may use: CSS-wide keywords, style words, text alignment and named colours.
const KEYWORDS: &[&str] = &[
    "auto",
    "aqua",
    "bold",
    "bolder",
    "black",
    "blue",
    "center",
    "currentcolor",
    "dashed",
    "dotted",
    "double",
    "end",
    "fuchsia",
    "gray",
    "green",
    "grey",
    "inherit",
    "initial",
    "italic",
    "justify",
    "lighter",
    "lime",
    "line-through",
    "maroon",
    "navy",
    "none",
    "normal",
    "oblique",
    "olive",
    "orange",
    "pink",
    "purple",
    "red",
    "silver",
    "solid",
    "start",
    "teal",
    "transparent",
    "underline",
    "white",
    "yellow",
];

/// The colour functions a value may call. Their arguments are digits, `.`, `,`, `%`, `/`, `-` and spaces only.
const COLOUR_FUNCTIONS: &[&str] = &["rgb", "rgba", "hsl", "hsla"];

/// Whether `ident` is a lowercase identifier: a letter, then letters, digits or `-`, at most [`IDENT_MAX`] bytes.
#[must_use]
pub fn is_ident(ident: &str) -> bool {
    let bytes = ident.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= IDENT_MAX
        && bytes[0].is_ascii_lowercase()
        && bytes.iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

/// Canonical text of a selector, or `None` when it is outside the grammar. Accepted: `tag`, `.class`, `tag.a.b`,
/// compounds joined by one space or by `>`. Attributes, pseudo-classes, ids, `*`, `,` and `+`/`~` are refused.
#[must_use]
pub fn parse_selector(src: &str) -> Option<String> {
    if src.is_empty() || src.len() > SELECTOR_MAX {
        return None;
    }
    let spaced = src.replace('>', " > ");
    let tokens: Vec<&str> = spaced.split_whitespace().collect();
    let mut out: Vec<&str> = Vec::with_capacity(tokens.len());
    for (index, token) in tokens.iter().enumerate() {
        if *token == ">" {
            let between = index > 0 && index + 1 < tokens.len();
            let neighbours_are_compounds = between && tokens[index - 1] != ">" && tokens[index + 1] != ">";
            if !neighbours_are_compounds {
                return None;
            }
        } else if !is_compound(token) {
            return None;
        }
        out.push(token);
    }
    if out.is_empty() { None } else { Some(out.join(" ")) }
}

/// One compound: an optional tag, then one or more `.class` names, and nothing else.
fn is_compound(token: &str) -> bool {
    let mut parts = token.split('.');
    let tag = parts.next().unwrap_or_default();
    let tag_ok = tag.is_empty() || is_ident(tag);
    let mut classes = 0;
    let classes_ok = parts.all(|class| {
        classes += 1;
        is_ident(class)
    });
    tag_ok && classes_ok && (!tag.is_empty() || classes > 0)
}

/// Canonical text of a value, or `None` when a token is outside the grammar.
#[must_use]
pub fn parse_value(src: &str) -> Option<String> {
    if src.len() > VALUE_MAX {
        return None;
    }
    let bytes = src.as_bytes();
    let mut tokens: Vec<String> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if is_space(bytes[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && !is_space(bytes[i]) && bytes[i] != b'(' {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'(' {
            let name = &src[start..i];
            if !COLOUR_FUNCTIONS.contains(&name) {
                return None;
            }
            let close = i + 1 + src[i + 1..].find(')')?;
            let inner = &src[i + 1..close];
            if !inner.bytes().all(|b| b.is_ascii_digit() || b".,%/- ".contains(&b)) {
                return None;
            }
            let args = inner.split_whitespace().collect::<Vec<_>>().join(" ");
            tokens.push(format!("{name}({args})"));
            i = close + 1;
            if i < bytes.len() && !is_space(bytes[i]) {
                return None;
            }
        } else {
            tokens.push(simple_token(&src[start..i])?);
        }
        if tokens.len() > VALUE_TOKENS_MAX {
            return None;
        }
    }
    if tokens.is_empty() { None } else { Some(tokens.join(" ")) }
}

/// Space or tab.
fn is_space(byte: u8) -> bool {
    byte == b' ' || byte == b'\t'
}

/// One token without a function: a keyword, a hex colour, a length or a plain number. Returns it lowercased.
fn simple_token(word: &str) -> Option<String> {
    let lower = word.to_ascii_lowercase();
    if KEYWORDS.contains(&lower.as_str()) || is_hex_colour(&lower) || is_length(&lower) || is_number(&lower) {
        Some(lower)
    } else {
        None
    }
}

/// `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`.
fn is_hex_colour(word: &str) -> bool {
    let Some(digits) = word.strip_prefix('#') else { return false };
    matches!(digits.len(), 3 | 4 | 6 | 8) && digits.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A number with a `px`, `em`, `rem` or `%` unit.
fn is_length(word: &str) -> bool {
    ["px", "rem", "em", "%"].iter().any(|unit| word.strip_suffix(unit).is_some_and(is_number))
}

/// An optional `-`, digits, and an optional `.` with digits. At least one digit, at most 8 bytes.
fn is_number(word: &str) -> bool {
    let body = word.strip_prefix('-').unwrap_or(word);
    let mut parts = body.splitn(2, '.');
    let whole = parts.next().unwrap_or_default();
    let fraction = parts.next();
    let digits_ok = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let fraction_ok = fraction.is_none_or(|f| !f.is_empty() && digits_ok(f));
    let whole_ok = digits_ok(whole) && (!whole.is_empty() || fraction.is_some_and(|f| !f.is_empty()));
    word.len() <= 8 && whole_ok && fraction_ok
}
