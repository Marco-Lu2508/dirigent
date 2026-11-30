// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Gemini CLI's tools in Dirigent's terms: kind, title, locations, result text, failure and the `write_todos` plan.
//! Tool names follow gemini-cli's built-in tools (Codeg `src-tauri/src/parsers/gemini.rs`, `tool_call_is_error` and the
//! tool blocks of `parse_assistant_blocks`, lines 772-821 and 1000-1098).

use dirigent_types::{PlanEntry, PlanEntryPriority, PlanEntryStatus, ToolKind, ToolLocation};
use serde_json::Value;

use crate::text::{TOOL_OUTPUT_MAX_CHARS, truncate_chars};

/// The name of gemini-cli's todo tool; its calls are shown as the plan, not as tool calls.
pub(super) const TODO_TOOL: &str = "write_todos";

/// The first non-blank string among `keys` of a tool's arguments.
fn arg<'a>(args: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| args.get(*key).and_then(Value::as_str).filter(|text| !text.trim().is_empty()))
}

/// What kind of tool this is, for icons and grouping.
pub(super) fn kind_of(name: &str) -> ToolKind {
    match name {
        "read_file" | "read_many_files" => ToolKind::Read,
        "write_file" | "replace" | "edit" => ToolKind::Edit,
        "run_shell_command" => ToolKind::Execute,
        "glob" | "search_file_content" | "grep" | "list_directory" => ToolKind::Search,
        "web_fetch" | "google_web_search" => ToolKind::Fetch,
        _ => ToolKind::Other,
    }
}

/// A one-line title: the tool's display name, then the file it works on when the arguments name one.
pub(super) fn title_of(call: &Value, name: &str, args: &Value) -> String {
    let display = call
        .get("displayName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or(name);
    match arg(args, &["file_path", "absolute_path", "path"]) {
        Some(path) => format!("{display} {path}"),
        None => display.to_owned(),
    }
}

/// Files the call touches.
pub(super) fn locations_of(args: &Value) -> Vec<ToolLocation> {
    match arg(args, &["file_path", "absolute_path", "path"]) {
        Some(path) => vec![ToolLocation { path: path.to_owned(), line: None }],
        None => Vec::new(),
    }
}

/// Whether gemini recorded the call as failed or cancelled.
pub(super) fn failed(call: &Value) -> bool {
    call.get("status").and_then(Value::as_str).is_some_and(|status| {
        matches!(
            status.to_ascii_lowercase().as_str(),
            "error" | "failed" | "failure" | "cancelled" | "canceled"
        )
    })
}

/// The output a call shows: its `resultDisplay` text or summary, else its raw `result`, capped at the transcript's
/// output limit.
pub(super) fn output_text(call: &Value) -> Option<String> {
    let display = call.get("resultDisplay").and_then(display_text);
    let text = display.or_else(|| call.get("result").and_then(json_text))?;
    Some(truncate_chars(&text, TOOL_OUTPUT_MAX_CHARS))
}

fn display_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.trim()).filter(|text| !text.is_empty()).map(str::to_owned),
        Value::Object(_) => value
            .get("summary")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        _ => None,
    }
}

fn json_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.trim()).filter(|text| !text.is_empty()).map(str::to_owned),
        Value::Null => None,
        other => serde_json::to_string(other).ok(),
    }
}

/// The plan a `write_todos` call sets, or `None` when its arguments hold no todo list.
pub(super) fn plan_entries(args: &Value) -> Option<Vec<PlanEntry>> {
    let todos = args.get("todos")?.as_array()?;
    Some(
        todos
            .iter()
            .filter_map(|todo| {
                let content = todo.get("description").or_else(|| todo.get("content"))?.as_str()?.trim();
                (!content.is_empty()).then(|| PlanEntry {
                    content: content.to_owned(),
                    priority: PlanEntryPriority::Medium,
                    status: plan_status(todo.get("status").and_then(Value::as_str)),
                })
            })
            .collect(),
    )
}

fn plan_status(status: Option<&str>) -> PlanEntryStatus {
    match status {
        Some("in_progress") => PlanEntryStatus::InProgress,
        Some("completed") => PlanEntryStatus::Completed,
        _ => PlanEntryStatus::Pending,
    }
}

/// The title a `update_topic` call gave the session (gemini's generated title), trimmed and capped at 100 characters.
pub(super) fn topic_title(args: &Value) -> Option<String> {
    arg(args, &["title"]).map(|title| truncate_chars(title.trim(), 100))
}
