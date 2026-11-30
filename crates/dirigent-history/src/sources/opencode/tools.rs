// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Maps `OpenCode` `tool` parts to transcript events: a tool call with its kind, title and locations, then its result.
//! Tool names follow Codeg's normalisation (`src-tauri/src/parsers/opencode.rs`, lines 1698-1934). `todowrite`
//! becomes a plan, as the mapping table in `docs/plans/P1-history-parsers.md` asks for.

use dirigent_types::{
    PlanEntry, PlanEntryPriority, PlanEntryStatus, SessionEventKind, ToolCall, ToolCallId, ToolCallStatus,
    ToolCallUpdate, ToolContent, ToolKind, ToolLocation,
};
use serde_json::Value;

/// The most output kept per tool result, in bytes; longer output is cut at a character boundary.
const MAX_OUTPUT_BYTES: usize = 64 * 1024;

/// The events of one `tool` part: the call, and its result once the part has one. A part without a `callID`
/// yields nothing.
pub(super) fn tool_events(part: &Value) -> Vec<SessionEventKind> {
    let Some(call_id) = part.get("callID").and_then(Value::as_str).filter(|id| !id.is_empty()) else {
        return Vec::new();
    };
    let name = part.get("tool").and_then(Value::as_str).unwrap_or_default();
    let state = part.get("state");
    let input = state.and_then(|state| state.get("input")).cloned().unwrap_or(Value::Null);
    let status = state.and_then(|state| state.get("status")).and_then(Value::as_str).unwrap_or_default();

    if name == "todowrite" {
        return plan_events(&input, status);
    }

    let mut events = vec![SessionEventKind::ItemAdded(dirigent_types::TranscriptItem::ToolCall(ToolCall {
        id: ToolCallId::new(call_id),
        title: title_of(name, state, &input),
        kind: kind_of(name),
        status: ToolCallStatus::Pending,
        content: Vec::new(),
        locations: locations_of(&input, state),
        raw_input: (!input.is_null()).then(|| input.clone()),
    }))];

    let finished = match status {
        "completed" => {
            Some((ToolCallStatus::Completed, state.and_then(|s| s.get("output")).and_then(Value::as_str)))
        }
        "error" => Some((ToolCallStatus::Failed, state.and_then(|s| s.get("error")).and_then(Value::as_str))),
        _ => None,
    };
    if let Some((status, text)) = finished {
        // A successful edit keeps its diff as the content (its text output, "Edit applied.", is noise); an edit
        // that names no file or new text keeps the text.
        let diff = (name == "edit" && status == ToolCallStatus::Completed)
            .then(|| edit_diff(&input, state))
            .flatten();
        let content = match diff {
            Some(diff) => Some(vec![diff]),
            None => text
                .filter(|text| !text.is_empty())
                .map(|text| vec![ToolContent::Text { text: cap_output(text) }]),
        };
        events.push(SessionEventKind::ToolCallUpdated(ToolCallUpdate {
            id: ToolCallId::new(call_id),
            title: None,
            kind: None,
            status: Some(status),
            content,
            locations: None,
            raw_input: None,
        }));
    }
    events
}

/// The diff of an `edit` call, under Codeg's argument names (`canonical_file_tool_input`): `filePath`, `path` or
/// `file_path`, `oldString` or `old_string`, `newString` or `new_string`; the path may also come from the result's
/// `metadata.filediff.file`. `None` when the call names no file or no new text.
fn edit_diff(input: &Value, state: Option<&Value>) -> Option<ToolContent> {
    let path = path_of(input, state)?;
    let text = |keys: &[&str]| keys.iter().find_map(|key| input.get(*key).and_then(Value::as_str));
    let new_text = text(&["newString", "new_string"])?;
    let old_text = text(&["oldString", "old_string"]).map(str::to_owned);
    Some(ToolContent::Diff { path, old_text, new_text: new_text.to_owned() })
}

/// The file a call names: `filePath`, `path` or `file_path` of its input, else the file `OpenCode` resolved in
/// `metadata.filediff.file`.
fn path_of(input: &Value, state: Option<&Value>) -> Option<String> {
    ["filePath", "path", "file_path"]
        .iter()
        .find_map(|key| input.get(*key).and_then(Value::as_str))
        .or_else(|| {
            state
                .and_then(|state| state.get("metadata"))
                .and_then(|metadata| metadata.get("filediff"))
                .and_then(|diff| diff.get("file"))
                .and_then(Value::as_str)
        })
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
}

/// The plan a `todowrite` call sets: its `todos` entries, each with `content`, `status` and `priority`.
fn plan_events(input: &Value, status: &str) -> Vec<SessionEventKind> {
    if status != "completed" {
        return Vec::new();
    }
    let todos = input.get("todos").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let entries = todos
        .iter()
        .filter_map(|todo| {
            let content = todo.get("content").and_then(Value::as_str)?.to_owned();
            Some(PlanEntry {
                content,
                priority: match todo.get("priority").and_then(Value::as_str) {
                    Some("high") => PlanEntryPriority::High,
                    Some("low") => PlanEntryPriority::Low,
                    _ => PlanEntryPriority::Medium,
                },
                status: match todo.get("status").and_then(Value::as_str) {
                    Some("in_progress") => PlanEntryStatus::InProgress,
                    Some("completed") => PlanEntryStatus::Completed,
                    _ => PlanEntryStatus::Pending,
                },
            })
        })
        .collect();
    vec![SessionEventKind::PlanUpdated { entries }]
}

/// What kind of tool this is, for icons and grouping.
fn kind_of(name: &str) -> ToolKind {
    match name {
        "read" => ToolKind::Read,
        "write" | "edit" | "patch" | "apply_patch" | "multiedit" => ToolKind::Edit,
        "bash" | "shell" => ToolKind::Execute,
        "grep" | "glob" | "list" | "ls" | "search" => ToolKind::Search,
        "webfetch" | "websearch" | "fetch" => ToolKind::Fetch,
        "task" => ToolKind::Think,
        _ => ToolKind::Other,
    }
}

/// A one-line title: `OpenCode`'s own title when it set one, else the tool name with its main argument.
fn title_of(name: &str, state: Option<&Value>, input: &Value) -> String {
    if let Some(title) =
        state.and_then(|state| state.get("title")).and_then(Value::as_str).filter(|t| !t.is_empty())
    {
        return title.to_owned();
    }
    let arg = ["filePath", "path", "command", "pattern", "url", "query", "description"]
        .iter()
        .find_map(|key| input.get(*key).and_then(Value::as_str).filter(|text| !text.trim().is_empty()));
    match arg {
        Some(arg) => format!("{name} {}", arg.lines().next().unwrap_or_default().trim()),
        None => name.to_owned(),
    }
}

/// The file a call touches.
fn locations_of(input: &Value, state: Option<&Value>) -> Vec<ToolLocation> {
    path_of(input, state).map_or_else(Vec::new, |path| vec![ToolLocation { path, line: None }])
}

/// Cuts `text` to at most [`MAX_OUTPUT_BYTES`] bytes, at a character boundary.
fn cap_output(text: &str) -> String {
    if text.len() <= MAX_OUTPUT_BYTES {
        return text.to_owned();
    }
    let mut end = MAX_OUTPUT_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}
