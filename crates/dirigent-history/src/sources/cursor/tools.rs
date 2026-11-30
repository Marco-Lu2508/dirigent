// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Cursor's tool calls in Dirigent's terms: kind, title, locations, input and the status and output of the result.
//! Ported from Codeg's `decode_tool_variant` (cursor.rs 1546-1864), reduced to the variants below. Every other
//! `agent.v1.ToolCall` field number is kept by name and kind `Other`, with no input and no output.

use dirigent_types::{ToolCallStatus, ToolKind, ToolLocation};
use serde_json::{Value, json};

use crate::proto::{first_bytes, first_str, first_varint};

/// How one tool call reads in the transcript.
pub(super) struct Call {
    /// One-line title.
    pub(super) title: String,
    /// Kind of tool.
    pub(super) kind: ToolKind,
    /// Files the call touches.
    pub(super) locations: Vec<ToolLocation>,
    /// The input the agent passed, when it is decoded.
    pub(super) raw_input: Option<Value>,
}

/// The name of a tool variant by its `agent.v1.ToolCall` field number. Variants without a name here are not tool
/// calls the fold shows.
pub(super) fn name(number: u32) -> Option<&'static str> {
    Some(match number {
        1 => "shell",
        3 => "delete",
        4 => "glob",
        5 => "grep",
        8 => "read",
        9 => "update_todos",
        10 => "read_todos",
        12 => "edit",
        13 => "ls",
        14 => "read_lints",
        15 => "mcp",
        16 => "sem_search",
        17 => "create_plan",
        18 => "web_search",
        19 => "task",
        37 => "web_fetch",
        1000 => "execute",
        _ => return None,
    })
}

/// How a call with variant `number` and argument message `args` reads.
pub(super) fn describe(number: u32, args: Option<&[u8]>) -> Call {
    let name = name(number).unwrap_or("tool");
    let plain =
        || Call { title: name.to_owned(), kind: ToolKind::Other, locations: Vec::new(), raw_input: None };
    let Some(args) = args else { return plain() };
    match number {
        1 => {
            let command = first_str(args, 1).unwrap_or_default();
            let title = if command.trim().is_empty() { "shell".to_owned() } else { command.to_owned() };
            Call {
                title,
                kind: ToolKind::Execute,
                locations: Vec::new(),
                raw_input: Some(json!({ "command": command })),
            }
        }
        3 => file_call("Delete", ToolKind::Delete, first_str(args, 1)),
        8 => file_call("Read", ToolKind::Read, first_str(args, 1)),
        12 => file_call("Edit", ToolKind::Edit, first_str(args, 1)),
        4 => {
            let pattern = first_str(args, 2).unwrap_or_default();
            Call {
                title: format!("Glob {pattern}"),
                kind: ToolKind::Search,
                locations: Vec::new(),
                raw_input: Some(json!({ "pattern": pattern, "path": first_str(args, 1) })),
            }
        }
        5 => {
            let pattern = first_str(args, 1).unwrap_or_default();
            Call {
                title: format!("Grep {pattern}"),
                kind: ToolKind::Search,
                locations: Vec::new(),
                raw_input: Some(json!({ "pattern": pattern, "path": first_str(args, 2) })),
            }
        }
        _ => plain(),
    }
}

/// A file-touching call: its title names the path and its location is the path.
fn file_call(verb: &str, kind: ToolKind, path: Option<&str>) -> Call {
    let path = path.unwrap_or_default();
    Call {
        title: format!("{verb} {path}"),
        kind,
        locations: vec![ToolLocation { path: path.to_owned(), line: None }],
        raw_input: Some(json!({ "file_path": path })),
    }
}

/// The status and output of a tool result, by variant. Shell: `success` (1) with output from field 10, else
/// stdout (5) and stderr (6) joined, a non-zero exit code (3) fails; `failure` (2) fails with its output; timeout (3)
/// and rejected (4) fail with a fixed message. Read and edit: `success` (1) yields the text, `error` (2..=7) fails.
/// Glob: `success` lists its files. Anything else completes with no output.
pub(super) fn result(number: u32, result: &[u8]) -> (ToolCallStatus, Option<String>) {
    match number {
        1 => shell_result(result),
        8 => match first_bytes(result, 1) {
            Some(success) => (ToolCallStatus::Completed, first_str(success, 1).map(str::to_owned)),
            None => (
                ToolCallStatus::Failed,
                first_bytes(result, 2).and_then(|err| first_str(err, 1)).map(str::to_owned),
            ),
        },
        4 => match first_bytes(result, 1) {
            Some(success) => {
                let files = crate::proto::all_bytes(success, 3).filter_map(|b| std::str::from_utf8(b).ok());
                let text = files.collect::<Vec<_>>().join("\n");
                (ToolCallStatus::Completed, (!text.is_empty()).then_some(text))
            }
            None => (ToolCallStatus::Completed, None),
        },
        _ => (ToolCallStatus::Completed, None),
    }
}

fn shell_result(result: &[u8]) -> (ToolCallStatus, Option<String>) {
    if let Some(success) = first_bytes(result, 1) {
        let exit = first_varint(success, 3).unwrap_or(0);
        let output =
            first_str(success, 10).filter(|text| !text.is_empty()).map(str::to_owned).or_else(|| {
                let stdout = first_str(success, 5).unwrap_or_default();
                let stderr = first_str(success, 6).unwrap_or_default();
                join_streams(stdout, stderr)
            });
        let status = if exit == 0 { ToolCallStatus::Completed } else { ToolCallStatus::Failed };
        return (status, output);
    }
    if let Some(failure) = first_bytes(result, 2) {
        let output = first_str(failure, 1).map(str::to_owned);
        return (ToolCallStatus::Failed, output);
    }
    if first_bytes(result, 3).is_some() {
        return (ToolCallStatus::Failed, Some("Command timed out".to_owned()));
    }
    if first_bytes(result, 4).is_some() {
        return (ToolCallStatus::Failed, Some("Command rejected".to_owned()));
    }
    (ToolCallStatus::Failed, None)
}

/// Stdout and stderr joined by a new line; `None` when both are empty.
pub(super) fn join_streams(stdout: &str, stderr: &str) -> Option<String> {
    match (stdout.is_empty(), stderr.is_empty()) {
        (true, true) => None,
        (false, true) => Some(stdout.to_owned()),
        (true, false) => Some(stderr.to_owned()),
        (false, false) => Some(format!("{stdout}\n{stderr}")),
    }
}
