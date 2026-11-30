// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! The assistant half of the Claude Code pass: response blocks, tool calls and their results, and usage counted
//! once per API response (Codeg `src-tauri/src/parsers/claude.rs`, lines 1931-2000, 2401-2500 and 3469-3539).

use dirigent_types::{
    NoticeLevel, SessionEventKind, StopReason, ToolCall, ToolCallId, ToolCallStatus, ToolCallUpdate,
    ToolContent, TranscriptItem,
};
use serde_json::Value;

use super::builder::{Builder, Last};
use super::records::{api_error_text, is_synthetic, str_at, tool_result_text, usage_of};
use super::tools;
use crate::meta::{TokenUsage, push_unique_model};
use crate::text::{TOOL_OUTPUT_MAX_CHARS, truncate_chars};

impl Builder {
    pub(super) fn assistant(&mut self, record: &Value) {
        if is_synthetic(record) {
            // Placeholders for local commands, except the one recording a request that failed for good.
            self.flush_stop();
            self.last = Last::Other;
            if let Some(text) = api_error_text(record) {
                self.emit(move || {
                    SessionEventKind::ItemAdded(TranscriptItem::Notice { level: NoticeLevel::Error, text })
                });
            }
            return;
        }
        if let Some(model) = str_at(record, "/message/model") {
            push_unique_model(&mut self.out.models, model);
        }
        let api_id = str_at(record, "/message/id").map(str::to_owned);
        if let Some(usage) = usage_of(record) {
            self.claim_usage(api_id.as_deref(), usage);
        }
        let api = match api_id.or_else(|| str_at(record, "/uuid").map(str::to_owned)) {
            Some(api) => api,
            None => self.synthetic_id("response").0,
        };
        if self.pending_stop.as_ref().is_some_and(|(pending, _)| *pending != api) {
            self.flush_stop();
        }
        match record.pointer("/message/content") {
            Some(Value::String(text)) => self.agent_text(&api, text),
            Some(Value::Array(blocks)) => {
                for block in blocks {
                    match block.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            if let Some(text) = block.get("text").and_then(Value::as_str) {
                                self.agent_text(&api, text);
                            }
                        }
                        Some("thinking") => {
                            if let Some(text) = block.get("thinking").and_then(Value::as_str) {
                                self.thought(&api, text);
                            }
                        }
                        Some("tool_use" | "server_tool_use") => self.tool_use(block),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        let stop = match str_at(record, "/message/stop_reason") {
            Some("end_turn" | "stop_sequence") => Some(StopReason::EndTurn),
            Some("max_tokens") => Some(StopReason::MaxTokens),
            Some("refusal") => Some(StopReason::Refusal),
            _ => None,
        };
        if let Some(stop) = stop {
            self.pending_stop = Some((api, stop));
        }
    }

    /// Claude Code writes every block of a response on its own line, each repeating the response's full usage:
    /// keep the largest payload per response id, and add lines without an id as they are.
    fn claim_usage(&mut self, api_id: Option<&str>, usage: TokenUsage) {
        match api_id {
            Some(id) => {
                let held = self.usage_by_message.entry(id.to_owned()).or_default();
                if usage.total() > held.total() {
                    *held = usage;
                }
            }
            None => self.out.usage.add(&usage),
        }
    }

    fn agent_text(&mut self, api: &str, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        if let Last::Text { api: open, id } = &self.last
            && open == api
        {
            let (id, chunk) = (id.clone(), format!("\n\n{text}"));
            self.emit(move || SessionEventKind::AgentMessageChunk { id, text: chunk });
            return;
        }
        let id = self.synthetic_id(api);
        self.out.message_count += 1;
        self.last = Last::Text { api: api.to_owned(), id: id.clone() };
        let text = text.to_owned();
        self.emit(move || SessionEventKind::AgentMessageChunk { id, text });
    }

    fn thought(&mut self, api: &str, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        // Fragments of one response's thinking continue each other directly.
        let id = match &self.last {
            Last::Thought { api: open, id } if open == api => id.clone(),
            _ => {
                let id = self.synthetic_id(api);
                self.last = Last::Thought { api: api.to_owned(), id: id.clone() };
                id
            }
        };
        let text = text.to_owned();
        self.emit(move || SessionEventKind::ThoughtChunk { id, text });
    }

    fn tool_use(&mut self, block: &Value) {
        self.last = Last::Other;
        let id = match block.get("id").and_then(Value::as_str).filter(|id| !id.is_empty()) {
            Some(id) => id.to_owned(),
            None => self.synthetic_id("tool").0,
        };
        let name = block.get("name").and_then(Value::as_str).unwrap_or("tool");
        let input = block.get("input").cloned().unwrap_or(Value::Null);
        if name == "TodoWrite"
            && let Some(entries) = tools::plan_of(&input)
        {
            self.plan_calls.insert(id);
            self.emit(move || SessionEventKind::PlanUpdated { entries });
            return;
        }
        let content = tools::diffs_of(name, &input);
        if !content.is_empty() {
            self.keeps_diff.insert(id.clone());
        }
        self.emit(move || {
            SessionEventKind::ItemAdded(TranscriptItem::ToolCall(ToolCall {
                id: ToolCallId::new(id),
                title: tools::title_of(name, &input),
                kind: tools::kind_of(name),
                status: ToolCallStatus::Pending,
                content,
                locations: tools::locations_of(name, &input),
                raw_input: Some(input),
            }))
        });
    }

    /// A tool result completes (or fails) its call. A successful edit keeps its diff as content.
    pub(super) fn tool_result(&mut self, block: &Value) {
        self.last = Last::Other;
        let Some(id) = block.get("tool_use_id").and_then(Value::as_str).filter(|id| !id.is_empty()) else {
            return;
        };
        if self.plan_calls.contains(id) {
            return;
        }
        let failed = block.get("is_error").and_then(Value::as_bool).unwrap_or(false);
        let keep_diff = !failed && self.keeps_diff.contains(id);
        let id = id.to_owned();
        self.emit(move || {
            let content = (!keep_diff).then(|| {
                let text = tool_result_text(block);
                if text.is_empty() {
                    Vec::new()
                } else {
                    vec![ToolContent::Text { text: truncate_chars(&text, TOOL_OUTPUT_MAX_CHARS) }]
                }
            });
            let status = if failed { ToolCallStatus::Failed } else { ToolCallStatus::Completed };
            SessionEventKind::ToolCallUpdated(ToolCallUpdate {
                status: Some(status),
                content,
                ..ToolCallUpdate::new(id)
            })
        });
    }
}
