// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Grok's vocabulary in Dirigent's terms: tool kinds and statuses, file locations, text blocks and stop reasons.
//! Ported from Codeg's `parse_updates` helpers (`src-tauri/src/parsers/grok.rs`, lines 708-1117 and 1514-1600),
//! reduced to what the transcript model shows.

use dirigent_types::{StopReason, ToolCallStatus, ToolKind, ToolLocation};
use serde_json::Value;

/// The kind of a tool call from its `_meta["x.ai/tool"].kind`. Unknown kinds are `Other`.
pub(super) fn kind_of(kind: Option<&str>) -> ToolKind {
    match kind.unwrap_or_default() {
        "read" => ToolKind::Read,
        "edit" | "write" => ToolKind::Edit,
        "delete" => ToolKind::Delete,
        "move" => ToolKind::Move,
        "search" | "list" => ToolKind::Search,
        "execute" => ToolKind::Execute,
        "fetch" => ToolKind::Fetch,
        "task" => ToolKind::Think,
        _ => ToolKind::Other,
    }
}

/// A call or update status. Grok writes lowercase values inside `update` and capitalised ones in the line-level
/// `_meta.updateParams`; both are accepted, case-insensitively. Anything else is `None` (unknown, not guessed).
pub(super) fn status_of(text: &str) -> Option<ToolCallStatus> {
    match text.to_ascii_lowercase().as_str() {
        "pending" => Some(ToolCallStatus::Pending),
        "in_progress" | "inprogress" => Some(ToolCallStatus::InProgress),
        "completed" => Some(ToolCallStatus::Completed),
        "failed" => Some(ToolCallStatus::Failed),
        _ => None,
    }
}

/// Files a call touches, from its raw input: the first of `target_file`, `file_path` or `path` that is a string.
pub(super) fn locations_of(input: Option<&Value>) -> Vec<ToolLocation> {
    let Some(input) = input else { return Vec::new() };
    ["target_file", "file_path", "path"]
        .iter()
        .find_map(|key| input.get(*key).and_then(Value::as_str).filter(|path| !path.is_empty()))
        .map(|path| ToolLocation { path: path.to_owned(), line: None })
        .into_iter()
        .collect()
}

/// The text of a content value: a single `{"text": …}` object, or an array of content blocks, each either
/// `{"type":"content","content":{"text":…}}` or `{"text":…}`. Text blocks are joined with a newline.
pub(super) fn text_blocks(value: Option<&Value>) -> String {
    let Some(value) = value else { return String::new() };
    let items: Vec<&Value> = match value {
        Value::Array(items) => items.iter().collect(),
        other => vec![other],
    };
    items
        .into_iter()
        .filter_map(|item| {
            let inner = item.get("content").filter(|content| content.is_object()).unwrap_or(item);
            inner.get("text").and_then(Value::as_str)
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Grok's `stop_reason` of a turn. A missing reason is an ordinary end.
pub(super) fn stop_reason_of(text: Option<&str>) -> StopReason {
    match text {
        None | Some("end_turn") => StopReason::EndTurn,
        Some("max_tokens") => StopReason::MaxTokens,
        Some("max_turn_requests") => StopReason::MaxTurnRequests,
        Some("refusal") => StopReason::Refusal,
        Some("cancelled" | "canceled") => StopReason::Cancelled,
        Some(other) => StopReason::Other(other.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_accept_both_casings() {
        assert_eq!(status_of("Pending"), Some(ToolCallStatus::Pending));
        assert_eq!(status_of("in_progress"), Some(ToolCallStatus::InProgress));
        assert_eq!(status_of("COMPLETED"), Some(ToolCallStatus::Completed));
        assert_eq!(status_of("weird"), None);
    }

    #[test]
    fn text_blocks_join_nested_and_flat_blocks() {
        let value = serde_json::json!([
            {"type": "content", "content": {"type": "text", "text": "a"}},
            {"text": "b"},
            {"type": "content", "content": {"type": "text", "text": ""}},
        ]);
        assert_eq!(text_blocks(Some(&value)), "a\nb");
        assert_eq!(text_blocks(Some(&serde_json::json!({"text": "solo"}))), "solo");
        assert_eq!(text_blocks(None), "");
    }

    #[test]
    fn locations_take_the_first_path_key() {
        let input = serde_json::json!({"file_path": "/home/dev/x.rs"});
        assert_eq!(locations_of(Some(&input))[0].path, "/home/dev/x.rs");
        assert!(locations_of(Some(&serde_json::json!({"command": "ls"}))).is_empty(), "no path, no location");
    }
}
