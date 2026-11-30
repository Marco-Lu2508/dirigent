// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! `CodeBuddy`'s tools in Dirigent's terms: kind, title, locations, diffs and the `TodoWrite` plan. The tool names and
//! argument names are the ones `Codeg` reads (`src-tauri/src/parsers/codebuddy.rs` 992-1008 for names, and `Codeg`'s
//! Claude tool helpers for the argument aliases). Only the file and command tools that the transcript shows are mapped;
//! everything else keeps its name as the title and gets the `Other` kind.

use dirigent_types::{PlanEntry, PlanEntryPriority, PlanEntryStatus, ToolKind, ToolLocation};
use serde_json::Value;

use crate::text::truncate_chars;

/// The first non-blank string among `keys` of a tool's arguments.
fn arg<'a>(input: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| input.get(*key).and_then(Value::as_str).filter(|text| !text.trim().is_empty()))
}

/// The kind of a tool, for icons and grouping.
#[must_use]
pub(super) fn kind_of(name: &str) -> ToolKind {
    match name {
        "Read" | "NotebookRead" => ToolKind::Read,
        "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => ToolKind::Edit,
        "Bash" | "BashOutput" | "KillBash" | "shell" | "exec_command" => ToolKind::Execute,
        "Glob" | "Grep" | "LS" => ToolKind::Search,
        "WebFetch" | "WebSearch" => ToolKind::Fetch,
        "Task" | "Agent" => ToolKind::Think,
        _ => ToolKind::Other,
    }
}

/// A one-line title: `Read src/main.rs`, the command a shell ran, and so on. Falls back to the tool's name.
#[must_use]
pub(super) fn title_of(name: &str, input: &Value) -> String {
    let short = |text: &str| truncate_chars(text.lines().next().unwrap_or_default().trim(), 80);
    let file = || arg(input, &["file_path", "path", "notebook_path"]);
    let title = match name {
        "Read" | "NotebookRead" => file().map(|path| format!("Read {path}")),
        "Write" => file().map(|path| format!("Write {path}")),
        "Edit" | "MultiEdit" | "NotebookEdit" => file().map(|path| format!("Edit {path}")),
        "Bash" => arg(input, &["description", "command"]).map(short),
        "Grep" => arg(input, &["pattern"]).map(|pattern| format!("Search \"{}\"", short(pattern))),
        "Glob" => arg(input, &["pattern"]).map(|pattern| format!("Find {}", short(pattern))),
        "WebFetch" => arg(input, &["url"]).map(|url| format!("Fetch {}", short(url))),
        "WebSearch" => arg(input, &["query"]).map(|query| format!("Search the web for \"{}\"", short(query))),
        "Task" | "Agent" => arg(input, &["description"]).map(short),
        _ => None,
    };
    title.unwrap_or_else(|| name.to_owned())
}

/// The files a call touches. `Read` reports its start line when the arguments give one.
#[must_use]
pub(super) fn locations_of(name: &str, input: &Value) -> Vec<ToolLocation> {
    if !matches!(name, "Read" | "NotebookRead" | "Write" | "Edit" | "MultiEdit" | "NotebookEdit") {
        return Vec::new();
    }
    let Some(path) = arg(input, &["file_path", "path", "notebook_path"]) else { return Vec::new() };
    let line = input.get("offset").and_then(Value::as_u64).and_then(|line| u32::try_from(line).ok());
    vec![ToolLocation { path: path.to_owned(), line }]
}

/// The diff an edit shows as its content: one `Diff` per edit, with the old and new text.
#[must_use]
pub(super) fn diffs_of(name: &str, input: &Value) -> Vec<dirigent_types::ToolContent> {
    if !matches!(name, "Write" | "Edit" | "MultiEdit") {
        return Vec::new();
    }
    let Some(path) = arg(input, &["file_path", "path"]) else { return Vec::new() };
    let edit = |old: Option<&str>, new: Option<&str>| {
        new.map(|new_text| dirigent_types::ToolContent::Diff {
            path: path.to_owned(),
            old_text: old.map(str::to_owned),
            new_text: new_text.to_owned(),
        })
    };
    if name == "MultiEdit" {
        return input
            .get("edits")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|item| edit(item.get("old_string")?.as_str(), item.get("new_string")?.as_str()))
            .collect();
    }
    let old = if name == "Edit" { arg(input, &["old_string"]) } else { None };
    let new = arg(input, &["new_string", "content"]);
    edit(old, new).into_iter().collect()
}

/// The plan a `TodoWrite` call sets, when its `todos` array is readable.
#[must_use]
pub(super) fn plan_of(input: &Value) -> Option<Vec<PlanEntry>> {
    let todos = input.get("todos")?.as_array()?;
    Some(
        todos
            .iter()
            .filter_map(|todo| {
                let content = todo.get("content").and_then(Value::as_str)?.trim();
                let status = match todo.get("status").and_then(Value::as_str)? {
                    "pending" => PlanEntryStatus::Pending,
                    "in_progress" => PlanEntryStatus::InProgress,
                    "completed" => PlanEntryStatus::Completed,
                    _ => return None,
                };
                Some(PlanEntry { content: content.to_owned(), priority: PlanEntryPriority::Medium, status })
            })
            .collect(),
    )
}
