// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Claude Code's tools in Dirigent's terms: kind, title, locations, diffs and the `TodoWrite` plan. The argument
//! aliases follow Codeg's `canonical_file_tool_input` (`src-tauri/src/parsers/claude.rs`, lines 3254-3467).

use dirigent_types::{PlanEntry, PlanEntryPriority, PlanEntryStatus, ToolContent, ToolKind, ToolLocation};
use serde_json::Value;

use crate::text::truncate_chars;

/// The first non-blank string among `keys` of a tool input.
fn arg<'a>(input: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| input.get(*key).and_then(Value::as_str).filter(|text| !text.trim().is_empty()))
}

fn file_arg(input: &Value) -> Option<&str> {
    arg(input, &["file_path", "path", "notebook_path"])
}

/// What kind of tool this is, for icons and grouping.
pub(super) fn kind_of(name: &str) -> ToolKind {
    match name {
        "Read" | "NotebookRead" => ToolKind::Read,
        "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => ToolKind::Edit,
        "Bash" | "BashOutput" | "KillBash" | "KillShell" => ToolKind::Execute,
        "Glob" | "Grep" | "LS" => ToolKind::Search,
        "WebFetch" | "WebSearch" => ToolKind::Fetch,
        "ExitPlanMode" => ToolKind::SwitchMode,
        "Task" | "Agent" => ToolKind::Think,
        _ => ToolKind::Other,
    }
}

/// A one-line title such as `Read src/main.rs` or the command a `Bash` call ran.
pub(super) fn title_of(name: &str, input: &Value) -> String {
    let short = |text: &str| truncate_chars(text.lines().next().unwrap_or_default().trim(), 80);
    let title = match name {
        "Read" | "NotebookRead" => file_arg(input).map(|path| format!("Read {path}")),
        "Write" => file_arg(input).map(|path| format!("Write {path}")),
        "Edit" | "MultiEdit" | "NotebookEdit" => file_arg(input).map(|path| format!("Edit {path}")),
        "Bash" => arg(input, &["description", "command_description"])
            .or_else(|| arg(input, &["command"]))
            .map(short),
        "Grep" => arg(input, &["pattern"]).map(|pattern| match arg(input, &["path", "file_path"]) {
            Some(path) => format!("Search \"{}\" in {path}", short(pattern)),
            None => format!("Search \"{}\"", short(pattern)),
        }),
        "Glob" => arg(input, &["pattern"]).map(|pattern| format!("Find {}", short(pattern))),
        "LS" => arg(input, &["path"]).map(|path| format!("List {path}")),
        "WebFetch" => arg(input, &["url"]).map(|url| format!("Fetch {}", short(url))),
        "WebSearch" => arg(input, &["query"]).map(|query| format!("Search the web for \"{}\"", short(query))),
        "Task" | "Agent" => arg(input, &["description"]).map(short),
        _ => None,
    };
    title.unwrap_or_else(|| name.to_owned())
}

/// Files the call touches; `Read` reports its start line.
pub(super) fn locations_of(name: &str, input: &Value) -> Vec<ToolLocation> {
    if !matches!(name, "Read" | "NotebookRead" | "Write" | "Edit" | "MultiEdit" | "NotebookEdit") {
        return Vec::new();
    }
    let line = input.get("offset").and_then(Value::as_u64).and_then(|line| u32::try_from(line).ok());
    let Some(path) = file_arg(input) else { return Vec::new() };
    vec![ToolLocation { path: path.to_owned(), line }]
}

/// The file changes an edit tool asked for, as diffs, so a reopened session shows what changed.
pub(super) fn diffs_of(name: &str, input: &Value) -> Vec<ToolContent> {
    let Some(path) = file_arg(input) else { return Vec::new() };
    let diff = |old: Option<&str>, new: &str| ToolContent::Diff {
        path: path.to_owned(),
        old_text: old.map(str::to_owned),
        new_text: new.to_owned(),
    };
    match name {
        "Write" => {
            // The CLI only renames a content alias when exactly one is present; so does this.
            let content =
                match (arg(input, &["content"]), arg(input, &["file_text"]), arg(input, &["file_content"])) {
                    (Some(content), _, _) => Some(content),
                    (None, Some(alias), None) | (None, None, Some(alias)) => Some(alias),
                    _ => None,
                };
            content.into_iter().map(|content| diff(None, content)).collect()
        }
        "Edit" => {
            match (arg(input, &["old_string", "old_str"]), input.get("new_string").or(input.get("new_str"))) {
                (Some(old), Some(Value::String(new))) => vec![diff(Some(old), new)],
                _ => Vec::new(),
            }
        }
        "MultiEdit" => input
            .get("edits")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|edit| {
                let old = edit.get("old_string").and_then(Value::as_str)?;
                let new = edit.get("new_string").and_then(Value::as_str)?;
                Some(diff(Some(old), new))
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The plan a `TodoWrite` call sets. `None` when the input has no todo list.
pub(super) fn plan_of(input: &Value) -> Option<Vec<PlanEntry>> {
    let todos = input.get("todos")?.as_array()?;
    let entries = todos
        .iter()
        .filter_map(|todo| {
            let content =
                todo.get("content").and_then(Value::as_str).filter(|text| !text.trim().is_empty())?;
            let status = match todo.get("status").and_then(Value::as_str) {
                Some("in_progress") => PlanEntryStatus::InProgress,
                Some("completed") => PlanEntryStatus::Completed,
                _ => PlanEntryStatus::Pending,
            };
            let priority = match todo.get("priority").and_then(Value::as_str) {
                Some("high") => PlanEntryPriority::High,
                Some("low") => PlanEntryPriority::Low,
                _ => PlanEntryPriority::Medium,
            };
            Some(PlanEntry { content: content.to_owned(), priority, status })
        })
        .collect();
    Some(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn titles_and_kinds_follow_the_tool() {
        assert_eq!(title_of("Read", &json!({"file_path": "/a/b.rs"})), "Read /a/b.rs");
        assert_eq!(title_of("Bash", &json!({"command": "cargo test\n--all"})), "cargo test");
        assert_eq!(title_of("Bash", &json!({"command": "ls", "description": "List files"})), "List files");
        assert_eq!(title_of("mcp__srv__do", &json!(null)), "mcp__srv__do");
        assert_eq!(kind_of("Grep"), ToolKind::Search);
        assert_eq!(kind_of("Unknown"), ToolKind::Other);
    }

    #[test]
    fn edit_aliases_become_diffs() {
        let input = json!({"path": "/x.rs", "old_str": "a", "new_str": "b"});
        assert_eq!(
            diffs_of("Edit", &input),
            vec![ToolContent::Diff {
                path: "/x.rs".into(),
                old_text: Some("a".into()),
                new_text: "b".into()
            }]
        );
        // Both content aliases at once: the CLI refuses to guess, and so does this.
        let both = diffs_of("Write", &json!({"file_path": "/x", "file_text": "1", "file_content": "2"}));
        assert!(both.is_empty(), "{both:?}");
        assert_eq!(diffs_of("Write", &json!({"file_path": "/x", "file_text": "1"})).len(), 1);
        let grep = diffs_of("Grep", &json!({"path": "/x"}));
        assert!(grep.is_empty(), "{grep:?}");
    }
}
