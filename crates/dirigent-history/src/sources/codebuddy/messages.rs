// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Record handling for one `CodeBuddy` pass: prompts, replies, reasoning, tool calls and their results, the `TodoWrite`
//! plan, and compaction boundaries. Ported from the `user`, `assistant`, `reasoning`, `function_call` and
//! `function_call_result` arms of `Codeg`'s `parse_detail` (`src-tauri/src/parsers/codebuddy.rs`, 1182-1240 for the
//! injected and compaction rules).
//!
//! Usage counts every record that carries `providerData.rawUsage` once. `Codeg` does the same, but it does not
//! deduplicate by response id, which the Claude source does; `CodeBuddy`'s records carry no response id here.
//!
//! Left out: image prompts (`image_blob_ref` items are not read), background-task notifications and their
//! lifecycle, sub-agent transcripts, the MCP envelope of deferred tools, the Read line-hint and the compaction summary.

use dirigent_types::{
    SessionEventKind, ToolCall, ToolCallId, ToolCallStatus, ToolCallUpdate, ToolContent, TranscriptItem,
};
use serde_json::Value;

use super::builder::Builder;
use super::records::{
    call_id, collect_text, compaction_notice, is_compaction, is_compaction_boundary, is_injected,
    reasoning_text, shown_user_text, tool_arguments, tool_failed, tool_name, tool_output_text, usage_of,
};
use super::tools;
use crate::text::{TOOL_OUTPUT_MAX_CHARS, truncate_chars};

impl Builder {
    /// A prompt the person typed. Injected and compaction records are never prompts.
    pub(super) fn user(&mut self, record: &Value) {
        if is_compaction(record) {
            if is_compaction_boundary(record) {
                self.emit(|| SessionEventKind::ItemAdded(compaction_notice()));
            }
            return;
        }
        if is_injected(record) {
            return;
        }
        let text = shown_user_text(collect_text(record, "input_text"));
        if text.trim().is_empty() {
            return;
        }
        let id = self.record_id(record, "user");
        self.note_prompt(text.trim());
        self.out.message_count += 1;
        self.emit(move || {
            SessionEventKind::ItemAdded(TranscriptItem::UserMessage { id, text, attachments: Vec::new() })
        });
    }

    /// A reply the agent wrote. Compaction replies are bookkeeping.
    pub(super) fn assistant(&mut self, record: &Value) {
        if is_compaction(record) {
            return;
        }
        self.add_usage(record);
        let text = collect_text(record, "output_text");
        if text.trim().is_empty() {
            return;
        }
        let id = self.record_id(record, "assistant");
        self.out.message_count += 1;
        self.emit(move || SessionEventKind::AgentMessageChunk { id, text });
    }

    /// A reasoning record: a thought, never counted as a message.
    pub(super) fn reasoning(&mut self, record: &Value) {
        let text = reasoning_text(record);
        if text.trim().is_empty() {
            return;
        }
        let id = self.record_id(record, "reasoning");
        self.emit(move || SessionEventKind::ThoughtChunk { id, text });
    }

    /// A tool call. `TodoWrite` becomes the plan; other calls become a pending tool call with their title and kind.
    pub(super) fn function_call(&mut self, record: &Value) {
        self.add_usage(record);
        let name = tool_name(record).to_owned();
        let id = call_id(record).unwrap_or_else(|| self.synthetic_id("tool").0);
        let input = tool_arguments(record);
        if name == "TodoWrite"
            && let Some(entries) = tools::plan_of(&input)
        {
            self.plan_calls.insert(id);
            self.emit(move || SessionEventKind::PlanUpdated { entries });
            return;
        }
        let content = tools::diffs_of(&name, &input);
        if !content.is_empty() {
            self.keeps_diff.insert(id.clone());
        }
        let title = tools::title_of(&name, &input);
        let kind = tools::kind_of(&name);
        let locations = tools::locations_of(&name, &input);
        self.emit(move || {
            SessionEventKind::ItemAdded(TranscriptItem::ToolCall(ToolCall {
                id: ToolCallId::new(id),
                title,
                kind,
                status: ToolCallStatus::Pending,
                content,
                locations,
                raw_input: Some(input),
            }))
        });
    }

    /// A tool result completes or fails its call. A successful edit keeps its diff as content.
    pub(super) fn function_result(&mut self, record: &Value) {
        let Some(id) = call_id(record) else { return };
        if self.plan_calls.contains(&id) {
            return;
        }
        let failed = tool_failed(record);
        let keep_diff = !failed && self.keeps_diff.contains(&id);
        let text = tool_output_text(record);
        let content = (!keep_diff).then(|| {
            if text.is_empty() {
                Vec::new()
            } else {
                vec![ToolContent::Text { text: truncate_chars(&text, TOOL_OUTPUT_MAX_CHARS) }]
            }
        });
        let status = if failed { ToolCallStatus::Failed } else { ToolCallStatus::Completed };
        self.emit(move || {
            SessionEventKind::ToolCallUpdated(ToolCallUpdate {
                status: Some(status),
                content,
                ..ToolCallUpdate::new(id)
            })
        });
    }

    /// Adds the usage a record carries, from `providerData.rawUsage`.
    fn add_usage(&mut self, record: &Value) {
        if let Some(usage) = usage_of(record) {
            self.out.usage.add(&usage);
        }
    }
}
