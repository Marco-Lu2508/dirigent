// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Codex `response_item` records: messages (only in files without `event_msg` messages), tool calls and their
//! results, and `update_plan`. Ported from Codeg's `response_item` arm (`src-tauri/src/parsers/codex.rs`,
//! 4533-6012) and call handling (3350-3470), reduced to what Dirigent's transcript model shows. Reasoning
//! `response_item`s are ignored: the `event_msg.agent_reasoning` records carry the same text.

use dirigent_types::{
    SessionEventKind, ToolCall, ToolCallId, ToolCallStatus, ToolCallUpdate, ToolContent, TranscriptItem,
};
use serde_json::Value;

use super::calls::{self, output_of, parse_args};
use super::fold::{Folder, is_injected};
use crate::text::{TOOL_OUTPUT_MAX_CHARS, truncate_chars};

impl Folder {
    /// Dispatches one `response_item` payload.
    pub(super) fn response_item(&mut self, payload: &Value) {
        let kind = payload.get("type").and_then(Value::as_str).unwrap_or_default();
        match kind {
            "message" => self.response_message(payload),
            "function_call" | "custom_tool_call" | "local_shell_call" => self.call(payload),
            "function_call_output" | "custom_tool_call_output" => self.call_output(payload),
            _ => {}
        }
    }

    /// A message is shown only when the file has no `event_msg` messages, which would otherwise be duplicates.
    fn response_message(&mut self, payload: &Value) {
        if self.event_messages {
            return;
        }
        let text = message_text(payload);
        if text.trim().is_empty() {
            return;
        }
        match payload.get("role").and_then(Value::as_str) {
            Some("user") if !is_injected(&text) => {
                let id = format!("user-{}", self.seq);
                self.push_user(id, text);
            }
            Some("assistant") => {
                let id = format!("agent-{}", self.seq);
                self.push_agent(id, text);
            }
            _ => {}
        }
    }

    /// A tool call: `update_plan` becomes a plan, every other call a tool call in the pending state.
    fn call(&mut self, payload: &Value) {
        let kind = payload.get("type").and_then(Value::as_str).unwrap_or_default();
        let name = payload.get("name").and_then(Value::as_str).unwrap_or(kind).to_owned();
        let id = call_id(payload).unwrap_or_else(|| format!("tool-{}", self.seq));
        let args = parse_args(payload);
        if name == "update_plan" {
            if let Some(entries) = calls::plan_of(&args) {
                self.plan_calls.insert(id);
                self.emit(move || SessionEventKind::PlanUpdated { entries });
            }
            return;
        }
        let patch = calls::patch_text(&name, &args);
        let (locations, content) = match &patch {
            Some(text) => {
                self.patch_calls.insert(id.clone());
                let text = truncate_chars(text, TOOL_OUTPUT_MAX_CHARS);
                (calls::patch_locations(&text), vec![ToolContent::Text { text }])
            }
            None => (Vec::new(), Vec::new()),
        };
        let title = calls::title_of(&name, &args);
        let tool_kind = calls::kind_of(&name);
        self.emit(move || {
            SessionEventKind::ItemAdded(TranscriptItem::ToolCall(ToolCall {
                id: ToolCallId::new(id),
                title,
                kind: tool_kind,
                status: ToolCallStatus::Pending,
                content,
                locations,
                raw_input: Some(args),
            }))
        });
    }

    /// A call's output completes it. A successful `apply_patch` keeps its patch as content, like an edit.
    fn call_output(&mut self, payload: &Value) {
        let Some(id) = call_id(payload) else { return };
        if self.plan_calls.contains(&id) {
            return;
        }
        let (text, failed) = output_of(payload);
        let keep_content = !failed && self.patch_calls.contains(&id);
        let status = if failed { ToolCallStatus::Failed } else { ToolCallStatus::Completed };
        let content = (!keep_content).then(|| {
            if text.is_empty() {
                Vec::new()
            } else {
                vec![ToolContent::Text { text: truncate_chars(&text, TOOL_OUTPUT_MAX_CHARS) }]
            }
        });
        self.emit(move || {
            SessionEventKind::ToolCallUpdated(ToolCallUpdate {
                status: Some(status),
                content,
                ..ToolCallUpdate::new(id)
            })
        });
    }
}

/// The call id that pairs a call with its output.
fn call_id(payload: &Value) -> Option<String> {
    ["call_id", "id"]
        .iter()
        .find_map(|key| payload.get(*key).and_then(Value::as_str).filter(|id| !id.is_empty()))
        .map(str::to_owned)
}

/// The text of a message: its text blocks joined with blank lines, images as `[image]`. A plain string content
/// is taken as it is.
fn message_text(payload: &Value) -> String {
    if let Some(text) = payload.get("content").and_then(Value::as_str) {
        return text.trim().to_owned();
    }
    let Some(blocks) = payload.get("content").and_then(Value::as_array) else { return String::new() };
    let parts: Vec<String> = blocks
        .iter()
        .filter_map(|block| match block.get("type").and_then(Value::as_str) {
            Some("input_text" | "output_text" | "text") => block
                .get("text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned),
            Some("input_image" | "image") => Some("[image]".to_owned()),
            _ => None,
        })
        .collect();
    parts.join("\n\n")
}
