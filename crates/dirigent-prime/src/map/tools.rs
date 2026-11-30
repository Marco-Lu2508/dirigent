//! Tool calls and user bash runs: start, partial output, result.

use dirigent_types::{
    SessionEventKind, ToolCall, ToolCallId, ToolCallStatus, ToolCallUpdate, ToolContent, ToolKind,
    TranscriptItem,
};
use serde_json::{Value, json};

use super::{MapState, OUTPUT_CAP};

/// Kind of a tool, as the ACP adapter names them.
pub(crate) fn tool_kind(name: &str) -> ToolKind {
    match name {
        "python_repl" | "python" | "ipython" | "bash" => ToolKind::Execute,
        "read" => ToolKind::Read,
        "edit" | "write" => ToolKind::Edit,
        _ => ToolKind::Other,
    }
}

/// Title of a tool call: `args.command`, else `args.path`, else the tool name. At most 120 characters.
pub(crate) fn title_for(name: &str, args: &Value) -> String {
    let raw = args
        .get("command")
        .and_then(Value::as_str)
        .or_else(|| args.get("path").and_then(Value::as_str))
        .unwrap_or(name);
    raw.chars().take(120).collect()
}

/// The text of a tool result (`{content: [{type: text, text}]}`, a bare block list, or a string), capped at the
/// output limit. Non-text blocks are skipped.
pub(crate) fn result_text(result: &Value) -> String {
    let blocks = result.get("content").unwrap_or(result);
    let mut text = match blocks {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    cap_tail(&mut text);
    text
}

/// Keeps the last [`OUTPUT_CAP`] bytes of `text`, cutting on a character boundary.
pub(crate) fn cap_tail(text: &mut String) {
    if text.len() > OUTPUT_CAP {
        let mut cut = text.len() - OUTPUT_CAP;
        while !text.is_char_boundary(cut) {
            cut += 1;
        }
        text.drain(..cut);
    }
}

/// A status-and-content update of a tool call. Empty text sets no content.
pub(crate) fn tool_update(id: &str, status: Option<ToolCallStatus>, text: String) -> SessionEventKind {
    let mut update = ToolCallUpdate::new(ToolCallId::new(id));
    update.status = status;
    if !text.is_empty() {
        update.content = Some(vec![ToolContent::Text { text }]);
    }
    SessionEventKind::ToolCallUpdated(update)
}

/// A tool starts. Arguments come from the event, else from the assistant message that announced the call.
pub(crate) fn tool_start(
    state: &mut MapState,
    id: &str,
    name: &str,
    args: &Value,
    out: &mut Vec<SessionEventKind>,
) {
    let known = state.tools.remove(id);
    let name = if name.is_empty() {
        known.as_ref().map_or_else(String::new, |k| k.name.clone())
    } else {
        name.to_owned()
    };
    let args = if args.is_null() { known.map_or(Value::Null, |k| k.args) } else { args.clone() };
    out.push(SessionEventKind::ItemAdded(TranscriptItem::ToolCall(ToolCall {
        id: ToolCallId::new(id),
        title: title_for(&name, &args),
        kind: tool_kind(&name),
        status: ToolCallStatus::InProgress,
        content: Vec::new(),
        locations: Vec::new(),
        raw_input: (!args.is_null()).then_some(args),
    })));
}

/// A tool finished: status from `isError`, content from the result.
pub(crate) fn tool_end(
    state: &mut MapState,
    id: &str,
    is_error: bool,
    result: &Value,
    out: &mut Vec<SessionEventKind>,
) {
    state.tools.remove(id);
    let status = if is_error { ToolCallStatus::Failed } else { ToolCallStatus::Completed };
    out.push(tool_update(id, Some(status), result_text(result)));
}

/// A user bash run starts.
pub(crate) fn bash_start(
    state: &mut MapState,
    run_id: &str,
    command: Option<&str>,
    out: &mut Vec<SessionEventKind>,
) {
    state.bash = Some(run_id.to_owned());
    state.bash_tail.clear();
    let title = command.map_or_else(|| "bash".to_owned(), |c| c.chars().take(120).collect());
    out.push(SessionEventKind::ItemAdded(TranscriptItem::ToolCall(ToolCall {
        id: ToolCallId::new(format!("bash:{run_id}")),
        title,
        kind: ToolKind::Execute,
        status: ToolCallStatus::InProgress,
        content: Vec::new(),
        locations: Vec::new(),
        raw_input: command.map(|c| json!({ "command": c })),
    })));
}

/// A chunk of bash output. The tail kept is capped at [`OUTPUT_CAP`].
pub(crate) fn bash_output(state: &mut MapState, chunk: &str, out: &mut Vec<SessionEventKind>) {
    let Some(run_id) = state.bash.clone() else {
        return;
    };
    state.bash_tail.push_str(chunk);
    cap_tail(&mut state.bash_tail);
    out.push(tool_update(&format!("bash:{run_id}"), None, state.bash_tail.clone()));
}

/// A user bash run ends. A non-zero exit code or a cancel is `Failed`.
pub(crate) fn bash_end(
    state: &mut MapState,
    exit_code: Option<i64>,
    cancelled: bool,
    out: &mut Vec<SessionEventKind>,
) {
    let Some(run_id) = state.bash.take() else {
        return;
    };
    let failed = cancelled || exit_code.is_some_and(|c| c != 0);
    let status = if failed { ToolCallStatus::Failed } else { ToolCallStatus::Completed };
    out.push(tool_update(&format!("bash:{run_id}"), Some(status), String::new()));
}
