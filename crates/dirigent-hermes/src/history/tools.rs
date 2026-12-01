//! Tool rows of the gateway projection: kind, location, diff and plan, the same rules the local `state.db` reader
//! applies to the stored `tool_calls` (`P1-hermes-interfaces.md` 4.1), kept equal on purpose (test 7).

use dirigent_types::{PlanEntry, PlanEntryPriority, PlanEntryStatus, ToolContent, ToolKind, ToolLocation};
use serde_json::Value;

/// Largest tool output kept, in characters (the 64 KiB cap of the transcript model).
pub(super) const OUTPUT_MAX_CHARS: usize = 64 * 1024;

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

/// The `path` argument as a location.
pub(super) fn locations(args: &Value) -> Vec<ToolLocation> {
    match args.get("path").and_then(Value::as_str).filter(|path| !path.is_empty()) {
        Some(path) => vec![ToolLocation { path: path.to_owned(), line: None }],
        None => Vec::new(),
    }
}

/// The diff a `patch` (replace mode) or `write_file` call announces.
pub(super) fn call_content(name: &str, args: &Value) -> Vec<ToolContent> {
    let Some(path) = args.get("path").and_then(Value::as_str).filter(|path| !path.is_empty()) else {
        return Vec::new();
    };
    let argument = |key: &str| args.get(key).and_then(Value::as_str).map(str::to_owned);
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

/// The plan of a `todo` call or result: its `todos` array. `cancelled` shows as completed (no such plan state).
/// `None` when `value` has no `todos` array.
pub(super) fn plan(value: &Value) -> Option<Vec<PlanEntry>> {
    let todos = value.get("todos")?.as_array()?;
    Some(
        todos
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
            .collect(),
    )
}
