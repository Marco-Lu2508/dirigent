// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Codex's tools in Dirigent's terms: kind, title, locations, the `apply_patch` file list and the `update_plan`
//! plan, plus the argument and output decoding (Codeg `src-tauri/src/parsers/codex.rs`, lines 1232-1260 and
//! 3350-3470, with the shell and patch names from the same file).

use dirigent_types::{PlanEntry, PlanEntryPriority, PlanEntryStatus, ToolKind, ToolLocation};
use serde_json::Value;

use crate::text::truncate_chars;

/// Shell tools Codex runs commands through; their calls are Execute calls titled by the command.
const SHELL_TOOLS: &[&str] = &["shell", "exec_command", "local_shell_call"];

/// Header lines of an `apply_patch` body that name a file.
const PATCH_HEADERS: &[&str] = &["*** Update File: ", "*** Add File: ", "*** Delete File: "];

/// What kind of tool a Codex call is.
pub(super) fn kind_of(name: &str) -> ToolKind {
    match name {
        n if SHELL_TOOLS.contains(&n) => ToolKind::Execute,
        "apply_patch" => ToolKind::Edit,
        "view_image" | "read_file" => ToolKind::Read,
        "web_search" | "web_search_call" => ToolKind::Search,
        _ => ToolKind::Other,
    }
}

/// The command a shell call runs. Codex sends it as `command` (a string or an argv array) or as `cmd`.
pub(super) fn command_of(input: &Value) -> Option<String> {
    let command =
        input.get("command").or_else(|| input.get("cmd")).or_else(|| input.pointer("/action/command"))?;
    match command {
        Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_owned()),
        Value::Array(argv) => {
            let words: Vec<&str> = argv.iter().filter_map(Value::as_str).collect();
            // A `bash -lc "..."` wrapper is shown as the script it runs.
            match words.as_slice() {
                [_, flag, script] if flag.starts_with("-l") || *flag == "-c" => Some((*script).to_owned()),
                _ if words.is_empty() => None,
                _ => Some(words.join(" ")),
            }
        }
        _ => None,
    }
}

/// A one-line title: the command of a shell call, otherwise the tool's name. At most 80 characters.
pub(super) fn title_of(name: &str, input: &Value) -> String {
    let raw = match kind_of(name) {
        ToolKind::Execute => command_of(input).unwrap_or_else(|| name.to_owned()),
        _ => name.to_owned(),
    };
    let first_line = raw.lines().next().unwrap_or_default().trim();
    truncate_chars(first_line, 80)
}

/// The files an `apply_patch` body touches: the `*** Update/Add/Delete File:` header paths, in order.
pub(super) fn patch_locations(patch: &str) -> Vec<ToolLocation> {
    patch
        .lines()
        .filter_map(|line| PATCH_HEADERS.iter().find_map(|header| line.strip_prefix(header)).map(str::trim))
        .filter(|path| !path.is_empty())
        .map(|path| ToolLocation { path: path.to_owned(), line: None })
        .collect()
}

/// The text of an `apply_patch` call: `input` for a custom tool call, or `patch` / `input` in the arguments.
pub(super) fn patch_text(name: &str, args: &Value) -> Option<String> {
    if name != "apply_patch" {
        return None;
    }
    match args {
        Value::String(text) => Some(text.clone()),
        _ => args.get("input").or_else(|| args.get("patch")).and_then(Value::as_str).map(str::to_owned),
    }
}

/// The plan an `update_plan` call sets: `plan` steps with `status`. `None` when the input has no plan.
pub(super) fn plan_of(input: &Value) -> Option<Vec<PlanEntry>> {
    let steps = input.get("plan")?.as_array()?;
    let entries = steps
        .iter()
        .filter_map(|step| {
            let content = step.get("step").and_then(Value::as_str).filter(|text| !text.trim().is_empty())?;
            let status = match step.get("status").and_then(Value::as_str) {
                Some("in_progress") => PlanEntryStatus::InProgress,
                Some("completed") => PlanEntryStatus::Completed,
                _ => PlanEntryStatus::Pending,
            };
            Some(PlanEntry { content: content.to_owned(), priority: PlanEntryPriority::Medium, status })
        })
        .collect();
    Some(entries)
}

/// The arguments of a call as JSON: `arguments` is a JSON string, `input` a string (a custom tool's patch) or an
/// object. Anything else is `Null`.
pub(super) fn parse_args(payload: &Value) -> Value {
    let raw = payload.get("arguments").or_else(|| payload.get("input")).or_else(|| payload.get("action"));
    match raw {
        Some(Value::String(text)) => {
            serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.clone()))
        }
        Some(value) => value.clone(),
        None => Value::Null,
    }
}

/// The output text of a call result and whether it failed. Shell output may be wrapped as a JSON object with an
/// `output` string and `metadata.exit_code`; a non-zero exit code is a failure.
pub(super) fn output_of(payload: &Value) -> (String, bool) {
    let raw = match payload.get("output") {
        Some(Value::String(text)) => text.as_str(),
        _ => return (String::new(), false),
    };
    match serde_json::from_str::<Value>(raw) {
        Ok(wrapped @ Value::Object(_)) if wrapped.get("output").is_some() => {
            let text = wrapped.get("output").and_then(Value::as_str).unwrap_or_default().to_owned();
            let failed =
                wrapped.pointer("/metadata/exit_code").and_then(Value::as_i64).is_some_and(|code| code != 0);
            (text, failed)
        }
        _ => (raw.to_owned(), false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shell_calls_are_execute_calls_titled_by_the_command() {
        assert_eq!(kind_of("exec_command"), ToolKind::Execute);
        assert_eq!(
            title_of("shell", &json!({"command": ["bash", "-lc", "cargo test\n--all"]})),
            "cargo test"
        );
        assert_eq!(title_of("local_shell_call", &json!({"action": {"command": ["ls", "-la"]}})), "ls -la");
        assert_eq!(title_of("update_plan", &json!({})), "update_plan");
    }

    #[test]
    fn patch_headers_name_the_files() {
        let patch =
            "*** Begin Patch\n*** Update File: src/a.rs\n@@\n-x\n+y\n*** Add File: b.md\n+hi\n*** End Patch";
        let paths: Vec<String> = patch_locations(patch).into_iter().map(|loc| loc.path).collect();
        assert_eq!(paths, ["src/a.rs", "b.md"]);
    }

    #[test]
    fn wrapped_output_reports_the_exit_code() {
        let ok = json!({"output": "{\"output\":\"hi\\n\",\"metadata\":{\"exit_code\":0}}"});
        assert_eq!(output_of(&ok), ("hi\n".to_owned(), false));
        let bad = json!({"output": "{\"output\":\"boom\",\"metadata\":{\"exit_code\":2}}"});
        assert_eq!(output_of(&bad), ("boom".to_owned(), true));
        assert_eq!(output_of(&json!({"output": "plain"})), ("plain".to_owned(), false));
    }
}
