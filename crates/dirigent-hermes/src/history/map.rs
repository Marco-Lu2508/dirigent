//! Maps the rows of Hermes' `session.transcript` onto transcript items (`P1-hermes-interfaces.md` 4.1). The rows are
//! already Hermes' display projection (the `_history_to_messages` of its TUI gateway): a tool call is one `tool` row
//! with its name and arguments (the output only for edit tools), a compaction handoff is a `compaction` row.

use dirigent_types::{
    Compaction, CompactionId, CompactionStatus, MessageId, NoticeLevel, SessionEventKind, ToolCall,
    ToolCallId, ToolCallStatus, ToolCallUpdate, Transcript, TranscriptItem,
};
use serde_json::Value;

use super::{HermesTranscript, tools};
use crate::gateway::StoredTranscriptRow;

/// Notice text for a refused user prompt (Hermes `persistence/conversation/messages.py`, `CONTENT_REFUSED_NOTICE`).
const REFUSED_NOTICE: &str =
    "This message was refused by the model's safety filter \u{2014} try a different query.";

/// Maps display rows to items. Rows that cannot be read are skipped with a warning; nothing here panics.
#[must_use]
pub fn map_stored_transcript(rows: &[StoredTranscriptRow]) -> HermesTranscript {
    let mut mapper = Mapper::default();
    for (index, row) in rows.iter().enumerate() {
        mapper.row(index, row);
    }
    HermesTranscript { items: mapper.transcript.items, warnings: mapper.warnings }
}

#[derive(Default)]
struct Mapper {
    transcript: Transcript,
    warnings: Vec<String>,
}

fn row_id(index: usize, row: &StoredTranscriptRow) -> String {
    row.row_id.map_or_else(|| format!("hermes:row{index}"), |id| format!("hermes:{id}"))
}

fn text_of(row: &StoredTranscriptRow) -> String {
    row.text.as_deref().map_or_default(str::trim).to_owned()
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
    cut.push('\u{2026}');
    cut
}

impl Mapper {
    fn push(&mut self, kind: &SessionEventKind) {
        self.transcript.apply(kind);
    }

    fn item(&mut self, item: TranscriptItem) {
        self.push(&SessionEventKind::ItemAdded(item));
    }

    fn row(&mut self, index: usize, row: &StoredTranscriptRow) {
        match row.row_kind.as_str() {
            "compaction" => return self.compaction(index, row),
            "message" | "" => {}
            other => return self.warn(index, &format!("unknown row kind `{other}`")),
        }
        match row.display_kind.as_deref() {
            Some("hidden" | "internal_notification" | "session_meta") => {}
            Some("failed_turn") => self.notice(row, NoticeLevel::Error),
            Some("process_complete" | "async_delegation_complete" | "steer") => {
                self.notice(row, NoticeLevel::Info);
            }
            _ => match row.role.as_str() {
                "user" => self.user(index, row),
                "assistant" => self.assistant(index, row),
                "tool" => self.tool(index, row),
                "system" => {}
                other => self.warn(index, &format!("unknown role `{other}`")),
            },
        }
    }

    fn warn(&mut self, index: usize, what: &str) {
        self.warnings.push(format!("row {index}: {what}; skipped"));
    }

    fn notice(&mut self, row: &StoredTranscriptRow, level: NoticeLevel) {
        let text = text_of(row);
        if !text.is_empty() {
            self.item(TranscriptItem::Notice { level, text });
        }
    }

    fn compaction(&mut self, index: usize, row: &StoredTranscriptRow) {
        let mut compaction =
            Compaction::new(CompactionId::new(row_id(index, row)), CompactionStatus::Completed);
        compaction.summary = Some(text_of(row)).filter(|text| !text.is_empty());
        self.item(TranscriptItem::Compaction(compaction));
    }

    fn user(&mut self, index: usize, row: &StoredTranscriptRow) {
        let text = text_of(row);
        if text.is_empty() {
            return;
        }
        self.item(TranscriptItem::UserMessage {
            id: MessageId::new(row_id(index, row)),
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

    fn assistant(&mut self, index: usize, row: &StoredTranscriptRow) {
        let id = row_id(index, row);
        let reasoning = row.reasoning_content.as_deref().or(row.reasoning.as_deref()).map(str::trim);
        if let Some(thought) = reasoning.filter(|text| !text.is_empty()) {
            self.push(&SessionEventKind::ThoughtChunk {
                id: MessageId::new(format!("{id}:reasoning")),
                text: thought.to_owned(),
            });
        }
        let text = text_of(row);
        if !text.is_empty() {
            self.push(&SessionEventKind::AgentMessageChunk { id: MessageId::new(id), text });
        }
    }

    fn tool(&mut self, index: usize, row: &StoredTranscriptRow) {
        let name = row.name.clone().filter(|name| !name.is_empty()).unwrap_or_else(|| "tool".to_owned());
        let args = row.args.clone().unwrap_or(Value::Null);
        let output = row.content.as_ref().map(|content| match content {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        });
        if name == "todo" {
            // The plan tool shows as a plan, not as a tool call: from the call's arguments, else from the result.
            let entries = tools::plan(&args).or_else(|| {
                output
                    .as_deref()
                    .and_then(|text| serde_json::from_str::<Value>(text).ok())
                    .and_then(|v| tools::plan(&v))
            });
            match entries {
                Some(entries) => self.push(&SessionEventKind::PlanUpdated { entries }),
                None => self.warn(index, "a todo row without a todos list"),
            }
            return;
        }
        let id = row
            .tool_call_id
            .clone()
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| format!("hermes:tool{index}"));
        self.item(TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new(id.clone()),
            title: name.clone(),
            kind: tools::kind(&name),
            status: ToolCallStatus::Pending,
            content: tools::call_content(&name, &args),
            locations: tools::locations(&args),
            raw_input: (!args.is_null()).then(|| args.clone()),
        }));
        let failed = output.as_deref().is_some_and(tools::failed);
        let keep_diff = !failed && tools::keeps_diff(&name);
        let content = output.filter(|_| !keep_diff).map(|text| {
            vec![dirigent_types::ToolContent::Text { text: truncate_chars(&text, tools::OUTPUT_MAX_CHARS) }]
        });
        self.push(&SessionEventKind::ToolCallUpdated(ToolCallUpdate {
            id: ToolCallId::new(id),
            title: None,
            kind: None,
            status: Some(if failed { ToolCallStatus::Failed } else { ToolCallStatus::Completed }),
            content,
            locations: None,
            raw_input: None,
        }));
    }
}
