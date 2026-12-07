//! Strict parser for the body of a fenced `dirigent-ui` block (D18). The input is untrusted agent output, so every
//! refusal happens on the untyped JSON tree before a typed [`UiSpec`] is built: size, string length, version, the
//! closed set of tags and fields, depth, node count, link schemes and the schema itself.

use serde_json::{Map, Value};

use super::limits::{MAX_INPUT_BYTES, check_href, check_language};
use super::{MAX_DEPTH, MAX_NODES, MAX_TEXT, UiSpec};

/// Why a spec was refused. Any refusal means the caller renders the raw block as plain text.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UiSpecError {
    /// The block is larger than 64 KiB; it was not parsed.
    #[error("spec is larger than 64 KiB")]
    TooLarge,
    /// The block is not JSON, or does not match the schema (wrong version, bad value, wrong type).
    #[error("spec does not match the schema: {0}")]
    Schema(String),
    /// A node has a tag outside the closed set.
    #[error("unknown tag `{0}`")]
    UnknownTag(String),
    /// A node or the spec has a field the tag does not define.
    #[error("unknown field `{0}`")]
    UnknownField(String),
    /// A link target uses a scheme outside http, https and mailto, or has no scheme at all.
    #[error("link scheme is not allowed")]
    BadScheme,
    /// Nodes nest deeper than [`MAX_DEPTH`] levels; the root is level 1.
    #[error("spec nests deeper than {MAX_DEPTH} levels")]
    TooDeep,
    /// The spec has more than [`MAX_NODES`] nodes.
    #[error("spec has more than {MAX_NODES} nodes")]
    TooManyNodes,
    /// A string is longer than [`MAX_TEXT`] characters.
    #[error("a string is longer than {MAX_TEXT} characters")]
    TextTooLong,
}

/// Parses and checks the body of a `dirigent-ui` block. See [`UiSpec::parse`].
pub(super) fn parse_spec(block: &str) -> Result<UiSpec, UiSpecError> {
    if block.len() > MAX_INPUT_BYTES {
        return Err(UiSpecError::TooLarge);
    }
    let value: Value = serde_json::from_str(block).map_err(|e| UiSpecError::Schema(e.to_string()))?;
    let root = value.as_object().ok_or_else(|| UiSpecError::Schema("spec is not an object".to_owned()))?;
    check_fields(root, &["version", "root"])?;
    if root.get("version").and_then(Value::as_u64) != Some(1) {
        return Err(UiSpecError::Schema("version must be 1".to_owned()));
    }
    check_strings(&value)?;
    let node = root.get("root").ok_or_else(|| UiSpecError::Schema("spec has no root".to_owned()))?;
    let mut count = 0;
    walk(node, 1, &mut count)?;
    serde_json::from_value(value).map_err(|e| UiSpecError::Schema(e.to_string()))
}

/// Refuses any key of `obj` that is not in `allowed`.
fn check_fields(obj: &Map<String, Value>, allowed: &[&str]) -> Result<(), UiSpecError> {
    match obj.keys().find(|key| !allowed.contains(&key.as_str())) {
        Some(key) => Err(UiSpecError::UnknownField(key.clone())),
        None => Ok(()),
    }
}

/// Refuses any string anywhere in the document that is longer than [`MAX_TEXT`] characters.
fn check_strings(value: &Value) -> Result<(), UiSpecError> {
    match value {
        Value::String(s) if s.chars().count() > MAX_TEXT => Err(UiSpecError::TextTooLong),
        Value::Array(items) => items.iter().try_for_each(check_strings),
        Value::Object(map) => map.values().try_for_each(check_strings),
        _ => Ok(()),
    }
}

/// Field names a node of each tag may carry, and the name of its child list if it has one.
fn shape(tag: &str) -> Result<(&'static [&'static str], Option<&'static str>), UiSpecError> {
    Ok(match tag {
        "card" => (&["kind", "title", "children"], Some("children")),
        "list" => (&["kind", "items"], Some("items")),
        "table" => (&["kind", "headers", "rows"], None),
        "chart" => (&["kind", "chart", "labels", "values"], None),
        "text" => (&["kind", "value"], None),
        "code" => (&["kind", "language", "value"], None),
        "badge" => (&["kind", "label", "tone"], None),
        "link" => (&["kind", "label", "href"], None),
        other => return Err(UiSpecError::UnknownTag(other.to_owned())),
    })
}

/// Walks one node: depth, node count, tag, fields, link target and code language, then its children.
fn walk(value: &Value, depth: usize, count: &mut usize) -> Result<(), UiSpecError> {
    if depth > MAX_DEPTH {
        return Err(UiSpecError::TooDeep);
    }
    *count += 1;
    if *count > MAX_NODES {
        return Err(UiSpecError::TooManyNodes);
    }
    let obj = value.as_object().ok_or_else(|| UiSpecError::Schema("node is not an object".to_owned()))?;
    let tag = obj
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| UiSpecError::Schema("node has no string kind".to_owned()))?;
    let (fields, children) = shape(tag)?;
    check_fields(obj, fields)?;
    match tag {
        "link" => check_href(str_field(obj, "href")?)?,
        "code" => check_language(str_field(obj, "language")?)?,
        _ => {}
    }
    if let Some(name) = children {
        let items = obj
            .get(name)
            .and_then(Value::as_array)
            .ok_or_else(|| UiSpecError::Schema(format!("`{name}` must be an array")))?;
        for child in items {
            walk(child, depth + 1, count)?;
        }
    }
    Ok(())
}

/// Reads a required string field of a node.
fn str_field<'a>(obj: &'a Map<String, Value>, name: &str) -> Result<&'a str, UiSpecError> {
    obj.get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| UiSpecError::Schema(format!("`{name}` must be a string")))
}
