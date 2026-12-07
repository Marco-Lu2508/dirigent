//! Text hygiene and the bounded, de-duplicating collector shared by the parsers.

use std::collections::HashSet;

use dirigent_types::{Capability, CapabilityKind};

use super::{CapabilityError, MAX_CAPABILITIES, MAX_NAME_BYTES, MAX_SOURCE_BYTES, MAX_VERSION_BYTES};

/// What a parser found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Parsed {
    /// The capabilities, in input order, at most [`MAX_CAPABILITIES`].
    pub items: Vec<Capability>,
    /// Rows or entries that were skipped (invalid field, duplicate, unknown status, unreadable line).
    pub skipped: usize,
    /// More valid entries existed than [`MAX_CAPABILITIES`].
    pub truncated: bool,
}

impl Parsed {
    /// The items, or [`CapabilityError::TooManyEntries`] when the listing was cut at the maximum: a truncated
    /// inventory is never returned.
    pub fn into_items(self) -> Result<Vec<Capability>, CapabilityError> {
        if self.truncated { Err(CapabilityError::TooManyEntries) } else { Ok(self.items) }
    }
}

/// Removes ANSI escape sequences (CSI, OSC and two-character escapes) and control characters from one line; a tab
/// becomes a space. Invalid UTF-8 never reaches here: callers decode lossily first.
#[must_use]
pub fn clean_text(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(next) = chars.next() {
                        if next == '\u{7}' {
                            break;
                        }
                        if next == '\u{1b}' {
                            if chars.peek() == Some(&'\\') {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            },
            '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Whether `name` is a safe capability name: 1 to [`MAX_NAME_BYTES`] bytes of ASCII letters, digits and `._-:@/+`,
/// starting with a letter, a digit, `@`, `.` or `/` (Pi lists local paths), without `..`.
#[must_use]
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else { return false };
    name.len() <= MAX_NAME_BYTES
        && (first.is_ascii_alphanumeric() || "@./".contains(first))
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-:@/+".contains(c))
        && !name.contains("..")
}

/// Whether `version` is a safe version string (ASCII letters, digits and `._-+`).
pub(crate) fn valid_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= MAX_VERSION_BYTES
        && version.chars().all(|c| c.is_ascii_alphanumeric() || "._-+".contains(c))
}

/// Whether `source` is a printable, non-empty string of at most [`MAX_SOURCE_BYTES`] bytes.
pub(crate) fn valid_source(source: &str) -> bool {
    !source.trim().is_empty()
        && source.len() <= MAX_SOURCE_BYTES
        && !source.chars().any(|c| c.is_control() || c == '\u{fffd}')
}

/// Validating, de-duplicating, bounded collector the parsers push into.
#[derive(Default)]
pub(crate) struct Collector {
    out: Parsed,
    seen: HashSet<(CapabilityKind, String)>,
}

impl Collector {
    /// Adds an entry when its fields are valid and its (kind, name) is new; counts it as skipped otherwise.
    pub(crate) fn push(
        &mut self,
        kind: CapabilityKind,
        name: &str,
        version: Option<&str>,
        source: &str,
        enabled: bool,
    ) {
        if !valid_name(name) || !version.is_none_or(valid_version) || !valid_source(source) {
            self.out.skipped += 1;
            return;
        }
        if self.seen.contains(&(kind, name.to_owned())) {
            self.out.skipped += 1;
            return;
        }
        if self.out.items.len() >= MAX_CAPABILITIES {
            self.out.truncated = true;
            return;
        }
        self.seen.insert((kind, name.to_owned()));
        self.out.items.push(Capability {
            kind,
            name: name.to_owned(),
            version: version.map(str::to_owned),
            source: source.to_owned(),
            enabled,
        });
    }

    /// Counts a line or entry that could not be read at all.
    pub(crate) fn skip(&mut self) {
        self.out.skipped += 1;
    }

    /// Whether more valid entries were seen than fit; parsers stop reading then.
    pub(crate) fn is_done(&self) -> bool {
        self.out.truncated
    }

    pub(crate) fn finish(self) -> Parsed {
        self.out
    }
}
