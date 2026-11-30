//! Tool calls and results: Hermes' OpenAI-style `tool_calls` JSON mapped onto Dirigent's tool items. Tool names are
//! the ones Hermes' registry defines (`tools/file_tools.py`, `tools/todo_tool.py`). Kinds and diffs follow
//! `P1-hermes-interfaces.md` section 2.3 (ACP `tools.py`), reduced to what the stored row carries.

use dirigent_types::{PlanEntry, PlanEntryPriority, PlanEntryStatus, ToolContent, ToolKind, ToolLocation};
use serde_json::Value;

use crate::text::truncate_chars;

/// Largest tool output kept in a transcript, in characters (the 64 KiB cap of the transcript model).
pub(super) const OUTPUT_MAX_CHARS: usize = 64 * 1024;

/// One call from a message's `tool_calls` array.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Call {
    /// The call id the result rows refer to.
    pub id: String,
    /// The tool name (`terminal`, `patch`, ...).
    pub name: String,
    /// The arguments: parsed when they were stored as a JSON string, else as given.
    pub arguments: Value,
}

/// Parses a `tool_calls` value. `None` when it is not a JSON array. Entries without a function name are skipped;
/// a missing call id gets a synthetic one from the row id and the position.
pub(super) fn parse_calls(raw: &str, row_id: i64) -> Option<Vec<Call>> {
    let Value::Array(entries) = serde_json::from_str::<Value>(raw).ok()? else { return None };
    let calls = entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let function = entry.get("function");
            let name = function.and_then(|f| f.get("name")).and_then(Value::as_str)?.to_owned();
            let id = entry
                .get("id")
                .or_else(|| entry.get("call_id"))
                .and_then(Value::as_str)
                .map_or_else(|| format!("hermes:{row_id}:{index}"), str::to_owned);
            let arguments = match function.and_then(|f| f.get("arguments")) {
                Some(Value::String(text)) => {
                    serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.clone()))
                }
                Some(other) => other.clone(),
                None => Value::Null,
            };
            Some(Call { id, name, arguments })
        })
        .collect();
    Some(calls)
}

/// The ACP kind of a tool name.
pub(super) fn kind(name: &str) -> ToolKind {
    match name {
        "read_file" => ToolKind::Read,
        "write_file" | "patch" => ToolKind::Edit,
        "search_files" | "session_search" => ToolKind::Search,
        "terminal" | "execute_code" | "process" => ToolKind::Execute,
        "web_search" | "web_extract" => ToolKind::Fetch,
        _ => ToolKind::Other,
    }
}

/// Whether a successful call of this tool keeps the diff it announced (its result then carries no content).
pub(super) fn keeps_diff(name: &str) -> bool {
    matches!(name, "write_file" | "patch")
}

/// The file a call touches, as a location. Only the `path` argument counts.
pub(super) fn locations(arguments: &Value) -> Vec<ToolLocation> {
    match arguments.get("path").and_then(Value::as_str).filter(|path| !path.is_empty()) {
        Some(path) => vec![ToolLocation { path: path.to_owned(), line: None }],
        None => Vec::new(),
    }
}

/// The content a call shows when it is issued: the diff of a replace-mode `patch` or of a `write_file`.
/// A V4A `patch` carries no old and new text here, so it shows no diff.
pub(super) fn call_content(name: &str, arguments: &Value) -> Vec<ToolContent> {
    let Some(path) = arguments.get("path").and_then(Value::as_str).filter(|path| !path.is_empty()) else {
        return Vec::new();
    };
    let argument = |key: &str| arguments.get(key).and_then(Value::as_str).map(str::to_owned);
    match name {
        "patch" => match (argument("old_string"), argument("new_string")) {
            (Some(old), Some(new)) => {
                vec![ToolContent::Diff { path: path.to_owned(), old_text: Some(old), new_text: new }]
            }
            _ => Vec::new(),
        },
        "write_file" => match argument("content") {
            Some(new) => vec![ToolContent::Diff { path: path.to_owned(), old_text: None, new_text: new }],
            None => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// Whether a tool result reports failure: a JSON object with `success: false` or a non-null `error`.
pub(super) fn failed(output: &str) -> bool {
    match serde_json::from_str::<Value>(output) {
        Ok(Value::Object(map)) => {
            map.get("success") == Some(&Value::Bool(false))
                || map.get("error").is_some_and(|error| !error.is_null())
        }
        _ => false,
    }
}

/// The output of a tool result as tool content, cut to the transcript cap.
pub(super) fn output_content(output: &str) -> Vec<ToolContent> {
    vec![ToolContent::Text { text: truncate_chars(output, OUTPUT_MAX_CHARS) }]
}

/// The plan of a `todo` result: its `todos` array. `cancelled` items become completed, the plan model has no
/// cancelled state. `None` when the output is not a `todos` result.
pub(super) fn plan(output: &str) -> Option<Vec<PlanEntry>> {
    let Value::Object(map) = serde_json::from_str::<Value>(output).ok()? else { return None };
    let Some(Value::Array(todos)) = map.get("todos") else { return None };
    let entries = todos
        .iter()
        .filter_map(|todo| {
            let content = todo.get("content").and_then(Value::as_str)?.to_owned();
            let status = match todo.get("status").and_then(Value::as_str) {
                Some("in_progress") => PlanEntryStatus::InProgress,
                Some("completed" | "cancelled") => PlanEntryStatus::Completed,
                _ => PlanEntryStatus::Pending,
            };
            Some(PlanEntry { content, priority: PlanEntryPriority::Medium, status })
        })
        .collect();
    Some(entries)
}
