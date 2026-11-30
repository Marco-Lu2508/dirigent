//! Folds Hermes' message rows into a transcript (`P1-history-parsers.md` mapping table and
//! `P1-hermes-interfaces.md` section 4.1). The summary and the transcript come from this one fold, so
//! `message_count` is the same in both (C7).

use std::collections::HashMap;

use dirigent_types::{
    MessageId, NoticeLevel, SessionEventKind, StopReason, ToolCall, ToolCallId, ToolCallStatus,
    ToolCallUpdate, Transcript, TranscriptItem,
};

use super::content;
use super::db::MessageRow;
use super::tools::{self, Call};
use crate::text::title_from_text;

/// Notice text for a refused user prompt (Hermes `persistence/conversation/messages.py:95`).
const REFUSED_NOTICE: &str =
    "This message was refused by the model's safety filter \u{2014} try a different query.";

/// The result of folding a session's rows.
pub(super) struct Folded {
    /// The items, built with [`Transcript::apply`].
    pub transcript: Transcript,
    /// The title fallback: the first prompt's first line (at most 100 characters).
    pub first_prompt: Option<String>,
    /// Tool-call payloads that were not valid JSON and so could not be shown.
    pub skipped: u32,
}

/// Folds `rows` (in insertion order) into a transcript.
pub(super) fn fold(rows: &[MessageRow]) -> Folded {
    let mut folder = Folder::default();
    for row in rows {
        folder.row(row);
    }
    Folded { transcript: folder.transcript, first_prompt: folder.first_prompt, skipped: folder.skipped }
}

/// Counts the user and agent messages of a transcript: the `message_count` of a summary.
pub(super) fn message_count(transcript: &Transcript) -> u32 {
    let count = transcript
        .items
        .iter()
        .filter(|item| {
            matches!(item, TranscriptItem::UserMessage { .. } | TranscriptItem::AgentMessage { .. })
        })
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// The transcript id of a row.
pub(super) fn message_id(row_id: i64) -> String {
    format!("hermes:{row_id}")
}

#[derive(Default)]
struct Folder {
    transcript: Transcript,
    /// Call id to tool name, so a result row can find the tool that produced it.
    calls: HashMap<String, String>,
    first_prompt: Option<String>,
    skipped: u32,
}

impl Folder {
    fn push(&mut self, kind: &SessionEventKind) {
        self.transcript.apply(kind);
    }

    fn item(&mut self, item: TranscriptItem) {
        self.push(&SessionEventKind::ItemAdded(item));
    }

    fn row(&mut self, row: &MessageRow) {
        match row.display_kind.as_deref() {
            Some("hidden" | "internal_notification" | "session_meta") => {}
            Some("failed_turn") => self.notice(row, NoticeLevel::Error),
            Some("process_complete" | "async_delegation_complete" | "steer") => {
                self.notice(row, NoticeLevel::Info);
            }
            _ => match row.role.as_str() {
                "user" => self.user(row),
                "assistant" => self.assistant(row),
                "tool" => self.tool_result(row),
                _ => {}
            },
        }
    }

    fn notice(&mut self, row: &MessageRow, level: NoticeLevel) {
        let text = content::text(row.content.as_deref());
        if !text.is_empty() {
            self.item(TranscriptItem::Notice { level, text });
        }
    }

    fn user(&mut self, row: &MessageRow) {
        let text = content::text(row.content.as_deref());
        if text.is_empty() {
            return;
        }
        if self.first_prompt.is_none() {
            self.first_prompt = title_from_text(&text);
        }
        self.item(TranscriptItem::UserMessage {
            id: MessageId::new(message_id(row.id)),
            text,
            attachments: Vec::new(),
        });
        if row.display_kind.as_deref() == Some("content_refused") {
            self.item(TranscriptItem::Notice {
                level: NoticeLevel::Warning,
                text: REFUSED_NOTICE.to_owned(),
            });
        }
    }

    fn assistant(&mut self, row: &MessageRow) {
        let id = message_id(row.id);
        let reasoning = row.reasoning_content.as_deref().or(row.reasoning.as_deref()).map(str::trim);
        if let Some(thought) = reasoning.filter(|text| !text.is_empty()) {
            self.push(&SessionEventKind::ThoughtChunk {
                id: MessageId::new(format!("{id}:reasoning")),
                text: thought.to_owned(),
            });
        }
        let text = content::text(row.content.as_deref());
        if !text.is_empty() {
            self.push(&SessionEventKind::AgentMessageChunk { id: MessageId::new(id), text });
        }
        if let Some(raw) = row.tool_calls.as_deref() {
            match tools::parse_calls(raw, row.id) {
                Some(calls) => calls.iter().for_each(|call| self.call(call)),
                None => self.skipped += 1,
            }
        }
        if let Some(reason) = row.finish_reason.as_deref().and_then(stop_reason) {
            self.push(&SessionEventKind::TurnEnded { stop_reason: reason });
        }
    }

    fn call(&mut self, call: &Call) {
        self.calls.insert(call.id.clone(), call.name.clone());
        // The plan tool shows as a plan, taken from its result (see `tool_result`), not as a tool call.
        if call.name == "todo" {
            return;
        }
        self.item(TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new(call.id.clone()),
            title: call.name.clone(),
            kind: tools::kind(&call.name),
            status: ToolCallStatus::Pending,
            content: tools::call_content(&call.name, &call.arguments),
            locations: tools::locations(&call.arguments),
            raw_input: Some(call.arguments.clone()),
        }));
    }

    fn tool_result(&mut self, row: &MessageRow) {
        let Some(call_id) = row.tool_call_id.clone() else { return };
        let name = self.calls.get(&call_id).cloned().or_else(|| row.tool_name.clone()).unwrap_or_default();
        let output = content::output(row.content.as_deref());
        if name == "todo"
            && let Some(entries) = tools::plan(&output)
        {
            self.push(&SessionEventKind::PlanUpdated { entries });
            return;
        }
        let failed = tools::failed(&output);
        // A successful edit keeps the diff announced by the call, so its result carries no content.
        let keep_diff = !failed && tools::keeps_diff(&name);
        self.push(&SessionEventKind::ToolCallUpdated(ToolCallUpdate {
            id: ToolCallId::new(call_id),
            title: None,
            kind: None,
            status: Some(if failed { ToolCallStatus::Failed } else { ToolCallStatus::Completed }),
            content: (!keep_diff).then(|| tools::output_content(&output)),
            locations: None,
            raw_input: None,
        }));
    }
}

/// A `finish_reason` as a turn end. Tool-use finishes continue the turn and end nothing.
fn stop_reason(finish: &str) -> Option<StopReason> {
    match finish.trim().to_ascii_lowercase().as_str() {
        "" | "tool_calls" | "tool_use" | "function_call" => None,
        "length" | "max_tokens" => Some(StopReason::MaxTokens),
        "content_filter" | "refusal" => Some(StopReason::Refusal),
        "cancelled" | "canceled" => Some(StopReason::Cancelled),
        _ => Some(StopReason::EndTurn),
    }
}
