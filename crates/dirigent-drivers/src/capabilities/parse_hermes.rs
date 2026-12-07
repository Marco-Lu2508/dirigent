//! Parser of `hermes skills list` (the rich table of `hermes_cli/skills_hub.py`, `do_list`).
//!
//! Documented shape: a box-drawing table (`┃ Name ┃ Category ┃ Source ┃ Trust ┃ Status ┃` header, `│` data rows; an
//! ASCII `|` table parses the same) followed by a summary line. Status is `enabled` or `disabled`; a collision note
//! may wrap onto a continuation row with an empty Name cell, which is ignored. Hermes prints no version for skills,
//! so `version` is `None`.

use dirigent_types::CapabilityKind;

use super::text::{Collector, Parsed, clean_text};
use super::{MAX_INPUT_BYTES, MAX_LINE_BYTES, ParseError};

const SEPARATORS: &[char] = &['┃', '│', '|'];

/// Splits a table line into trimmed cells; `None` when the line is not a table row.
fn cells(line: &str) -> Option<Vec<&str>> {
    let line = line.trim();
    let first = line.chars().next()?;
    if !SEPARATORS.contains(&first) {
        return None;
    }
    let inner = line.trim_matches(|c| SEPARATORS.contains(&c));
    Some(inner.split(SEPARATORS).map(str::trim).collect())
}

/// Column indexes of the header row, `None` when `cells` is not the skills header.
fn header(cells: &[&str]) -> Option<(usize, Option<usize>, usize)> {
    let find = |wanted: &str| cells.iter().position(|cell| cell.eq_ignore_ascii_case(wanted));
    Some((find("Name")?, find("Source"), find("Status")?))
}

/// Parses the output of `hermes skills list`. Rows with an unknown status, an invalid name or a duplicate name are
/// skipped (counted in [`Parsed::skipped`]).
pub fn parse_hermes(output: &str) -> Result<Parsed, ParseError> {
    if output.len() > MAX_INPUT_BYTES {
        return Err(ParseError::InputTooLarge);
    }
    let mut found = Collector::default();
    let mut columns = None;
    let mut width = 0;
    for raw in output.split('\n') {
        if found.is_done() {
            break;
        }
        if raw.len() > MAX_LINE_BYTES {
            if columns.is_some() {
                found.skip();
            }
            continue;
        }
        let line = clean_text(raw);
        let Some(row) = cells(&line) else { continue };
        let Some((name_at, source_at, status_at)) = columns else {
            if let Some(found_columns) = header(&row) {
                width = row.len();
                columns = Some(found_columns);
            }
            continue;
        };
        if row.len() != width {
            found.skip();
            continue;
        }
        let name = row[name_at];
        if name.is_empty() {
            continue; // continuation of a wrapped cell
        }
        let enabled = match row[status_at].split_whitespace().next() {
            Some("enabled") => true,
            Some("disabled") => false,
            _ => {
                found.skip();
                continue;
            }
        };
        let source = source_at.map_or("", |at| row[at]);
        found.push(
            CapabilityKind::Skill,
            name,
            None,
            if source.is_empty() { "hermes" } else { source },
            enabled,
        );
    }
    if columns.is_none() {
        return Err(ParseError::NoTable);
    }
    Ok(found.finish())
}
