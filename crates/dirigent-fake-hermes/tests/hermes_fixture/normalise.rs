//! Normalisation of recorded contract fixtures: ids, timestamps, temp paths and versions become stable placeholders,
//! object keys are sorted, and content is never rewritten.

use std::fmt::Write;

use serde_json::{Map, Value};

/// Placeholder for an id: uuids and opaque hex ids.
pub const ID: &str = "<id>";
/// Placeholder for a timestamp.
pub const TIMESTAMP: &str = "<timestamp>";
/// Placeholder for a temporary directory path.
pub const TEMP_PATH: &str = "<temp-path>";
/// Placeholder for a version string.
pub const VERSION: &str = "<version>";

/// Normalises a JSON value: keys are sorted, and id, timestamp, temp path and version values are replaced.
#[must_use]
pub fn normalise(value: &Value) -> Value {
    normalise_at(value, None)
}

fn normalise_at(value: &Value, key: Option<&str>) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut sorted = Map::new();
            for k in keys {
                sorted.insert(k.clone(), normalise_at(&map[k], Some(k)));
            }
            Value::Object(sorted)
        }
        Value::Array(items) => Value::Array(items.iter().map(|v| normalise_at(v, key)).collect()),
        Value::String(text) => Value::String(normalise_string(text, key)),
        Value::Number(_) if key.is_some_and(is_timestamp_key) => Value::String(TIMESTAMP.to_owned()),
        other => other.clone(),
    }
}

/// Keys whose values are timestamps. Only these keys replace numbers; a plain number elsewhere is content.
fn is_timestamp_key(key: &str) -> bool {
    key == "timestamp" || key == "created" || key == "updated" || key.ends_with("_at") || key.ends_with("_ms")
}

fn normalise_string(text: &str, key: Option<&str>) -> String {
    if key.is_some_and(is_timestamp_key) || looks_like_timestamp(text) {
        return TIMESTAMP.to_owned();
    }
    if key.is_some_and(|k| k == "version" || k.ends_with("_version")) {
        return VERSION.to_owned();
    }
    if key.is_some_and(is_id_key) {
        return ID.to_owned();
    }
    if looks_like_temp_path(text) {
        return TEMP_PATH.to_owned();
    }
    if text.contains("hermes-contract.") {
        return replace_embedded_temp_paths(text);
    }
    if looks_like_uuid(text) {
        return ID.to_owned();
    }
    text.to_owned()
}

/// Keys whose string values are opaque ids. Option ids and names are content and stay.
fn is_id_key(key: &str) -> bool {
    matches!(
        key,
        "id" | "sessionId"
            | "session_id"
            | "toolCallId"
            | "tool_call_id"
            | "job_id"
            | "request_id"
            | "requestId"
    )
}

/// Replaces every `.../hermes-contract.XXXX/...` path inside a longer text.
fn replace_embedded_temp_paths(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("hermes-contract.") {
        let start = rest[..at]
            .rfind(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '('))
            .map_or(0, |i| i + 1);
        let end = rest[at..]
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | ')' | ','))
            .map_or(rest.len(), |i| at + i);
        out.push_str(&rest[..start]);
        out.push_str(TEMP_PATH);
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// RFC 3339 shape: `YYYY-MM-DDTHH:MM:SS` followed by anything (fraction, zone).
fn looks_like_timestamp(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() >= 19
        && b[4] == b'-'
        && b[7] == b'-'
        && b[10] == b'T'
        && b[13] == b':'
        && b[16] == b':'
        && b[..4].iter().all(u8::is_ascii_digit)
}

fn looks_like_temp_path(text: &str) -> bool {
    text.starts_with("/tmp/") || text.contains("/.tmp")
}

/// A canonical uuid: 8-4-4-4-12 hex digits.
fn looks_like_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// Compares two normalised recordings. `None` when they are equal, otherwise a readable line-by-line diff.
#[must_use]
pub fn diff(recorded: &Value, live: &Value) -> Option<String> {
    if recorded == live {
        return None;
    }
    let left = serde_json::to_string_pretty(recorded).unwrap_or_default();
    let right = serde_json::to_string_pretty(live).unwrap_or_default();
    let left_lines: Vec<&str> = left.lines().collect();
    let right_lines: Vec<&str> = right.lines().collect();
    let mut out = String::from("recorded fixture and live output differ:\n");
    for i in 0..left_lines.len().max(right_lines.len()) {
        let l = left_lines.get(i).copied().unwrap_or("");
        let r = right_lines.get(i).copied().unwrap_or("");
        if l != r {
            let _ = writeln!(out, "line {}:\n  - {l}\n  + {r}", i + 1);
        }
    }
    Some(out)
}
