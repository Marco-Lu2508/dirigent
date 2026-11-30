// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Folds the decoded `gemini_coder.Step` payloads of one conversation into a summary and a transcript in one pass.
//! Field numbers follow Codeg's `Step` (antigravity.rs 809-1019): 4 `status`, 5 `metadata`, 14 `view_file`, 19
//! `user_input`, 20 `planner_response`, 24 `error_message`, 28 `run_command`, 31 `error`, 13 `grep_search`,
//! 15 `list_directory`, 23 `write_to_file`, 140 `generic_tool` (not read). Unknown fields are ignored.

use dirigent_types::{
    MessageId, NoticeLevel, SessionEventKind, ToolCall, ToolCallId, ToolCallStatus, ToolCallUpdate,
    ToolContent, Transcript, TranscriptItem,
};
use serde_json::Value;

use super::tools::kind_of;
use crate::proto::{Reader, all_bytes, first_bytes, first_str, first_varint};
use crate::text::title_from_text;

/// `CORTEX_STEP_STATUS_ERROR`.
const STEP_STATUS_ERROR: u64 = 7;

/// The summary and transcript of one conversation.
#[derive(Debug, Default)]
pub(super) struct Folded {
    pub(super) transcript: Transcript,
    pub(super) title: Option<String>,
    pub(super) message_count: u32,
    pub(super) first_ms: Option<i64>,
    pub(super) last_ms: Option<i64>,
}

/// Folds the steps in index order. Returns the summary and the number of steps whose payload cannot be decoded.
/// With `collect == false` the transcript is not built.
pub(super) fn fold(steps: &[(i64, Vec<u8>)], collect: bool) -> (Folded, u32) {
    let mut out = Folded::default();
    let mut skipped = 0;
    for (index, payload) in steps {
        if Reader::new(payload).any(|field| field.is_err()) {
            skipped += 1;
            continue;
        }
        let id = format!("step-{index}");
        if let Some(ms) = created_ms(payload) {
            out.first_ms = Some(out.first_ms.map_or(ms, |first| first.min(ms)));
            out.last_ms = Some(out.last_ms.map_or(ms, |last| last.max(ms)));
        }
        if let Some(text) = user_text(payload) {
            if out.title.is_none() {
                out.title = title_from_text(&text);
            }
            out.message_count += 1;
            push(
                &mut out,
                collect,
                &SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
                    id: MessageId::new(id.clone()),
                    text,
                    attachments: Vec::new(),
                }),
            );
        }
        if let Some(planner) = first_bytes(payload, 20) {
            out.message_count += u32::from(planner_reply(&mut out, planner, &id, collect));
        }
        result_step(&mut out, payload, &id, collect);
    }
    (out, skipped)
}

/// Applies an event to the transcript when collecting.
fn push(out: &mut Folded, collect: bool, event: &SessionEventKind) {
    if collect {
        out.transcript.apply(event);
    }
}

/// Epoch milliseconds of the step's `metadata.created_at`, when present and representable.
fn created_ms(payload: &[u8]) -> Option<i64> {
    let stamp = first_bytes(first_bytes(payload, 5)?, 1)?;
    let seconds = i64::try_from(first_varint(stamp, 1)?).ok()?;
    let nanos = i64::try_from(first_varint(stamp, 2).unwrap_or(0)).unwrap_or(0);
    seconds.checked_mul(1000)?.checked_add(nanos / 1_000_000)
}

/// The text the user sent: the plain query, else the reply to an agent question, else the structured parts.
fn user_text(payload: &[u8]) -> Option<String> {
    let input = first_bytes(payload, 19)?;
    let text = first_str(input, 1)
        .filter(|text| !text.trim().is_empty())
        .or_else(|| first_str(input, 2).filter(|text| !text.trim().is_empty()))
        .map_or_else(
            || {
                all_bytes(input, 3)
                    .filter_map(|item| first_str(item, 1))
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n")
            },
            str::to_owned,
        );
    let text = text.trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// Emits one planner reply: its thinking, its text and its tool announcements. Returns whether it showed text.
fn planner_reply(out: &mut Folded, planner: &[u8], id: &str, collect: bool) -> bool {
    if let Some(thinking) = first_str(planner, 3).map(str::trim).filter(|text| !text.is_empty()) {
        let event = SessionEventKind::ThoughtChunk {
            id: MessageId::new(format!("{id}#thought")),
            text: thinking.to_owned(),
        };
        push(out, collect, &event);
    }
    let text = first_str(planner, 1).map(str::trim).filter(|text| !text.is_empty());
    if let Some(text) = text {
        let event = SessionEventKind::AgentMessageChunk {
            id: MessageId::new(format!("{id}#text")),
            text: text.to_owned(),
        };
        push(out, collect, &event);
    }
    for (number, call) in all_bytes(planner, 7).enumerate() {
        announce_tool(out, call, &format!("{id}#call{number}"), collect);
    }
    text.is_some()
}

/// A tool call the model announced: a pending tool call item keyed by the call's own id.
fn announce_tool(out: &mut Folded, call: &[u8], fallback_id: &str, collect: bool) {
    let call_id = first_str(call, 1).filter(|id| !id.is_empty()).unwrap_or(fallback_id);
    let name = first_str(call, 2).unwrap_or_default();
    let raw_input = first_str(call, 3).and_then(|args| serde_json::from_str::<Value>(args).ok());
    let item = ToolCall {
        id: ToolCallId::new(call_id),
        title: name.to_owned(),
        kind: kind_of(name),
        status: ToolCallStatus::Pending,
        content: Vec::new(),
        locations: Vec::new(),
        raw_input,
    };
    push(out, collect, &SessionEventKind::ItemAdded(TranscriptItem::ToolCall(item)));
}

/// A step that carries an outcome: a command, a file view or write, a search, or an error.
fn result_step(out: &mut Folded, payload: &[u8], id: &str, collect: bool) {
    if let Some(details) =
        first_bytes(payload, 31).or_else(|| first_bytes(payload, 24).and_then(|s| first_bytes(s, 3)))
    {
        let text =
            first_str(details, 1).or_else(|| first_str(details, 2)).unwrap_or_default().trim().to_owned();
        if !text.is_empty() {
            let event =
                SessionEventKind::ItemAdded(TranscriptItem::Notice { level: NoticeLevel::Error, text });
            push(out, collect, &event);
        }
    }
    let Some((kind_text, output)) = outcome(payload) else {
        return;
    };
    let failed = first_varint(payload, 4) == Some(STEP_STATUS_ERROR) || kind_text.exit_nonzero;
    let status = if failed { ToolCallStatus::Failed } else { ToolCallStatus::Completed };
    let content: Vec<ToolContent> = output.map(|text| ToolContent::Text { text }).into_iter().collect();
    if let Some(call_id) = tool_call_id(payload) {
        let mut update = ToolCallUpdate::new(ToolCallId::new(call_id));
        update.status = Some(status);
        update.content = Some(content);
        push(out, collect, &SessionEventKind::ToolCallUpdated(update));
    } else {
        let item = ToolCall {
            id: ToolCallId::new(id),
            title: kind_text.title.to_owned(),
            kind: kind_text.kind,
            status,
            content,
            locations: Vec::new(),
            raw_input: None,
        };
        push(out, collect, &SessionEventKind::ItemAdded(TranscriptItem::ToolCall(item)));
    }
}

/// The tool call a result belongs to: `metadata.tool_call.id`, when the step names one.
fn tool_call_id(payload: &[u8]) -> Option<&str> {
    first_str(first_bytes(first_bytes(payload, 5)?, 4)?, 1).filter(|id| !id.is_empty())
}

/// What a result step is: its title and kind, whether a command exited non-zero, and its text output.
struct Outcome {
    title: &'static str,
    kind: dirigent_types::ToolKind,
    exit_nonzero: bool,
}

/// The outcome of a command, file view, file write or search step, with its output text.
fn outcome(payload: &[u8]) -> Option<(Outcome, Option<String>)> {
    if let Some(run) = first_bytes(payload, 28) {
        let exit_nonzero = first_varint(run, 6).is_some_and(|code| code != 0);
        let output = first_bytes(run, 21)
            .and_then(|combined| first_str(combined, 1))
            .or_else(|| first_str(run, 4))
            .map(str::to_owned);
        return Some((Outcome { title: "run_command", kind: kind_of("run_command"), exit_nonzero }, output));
    }
    if let Some(view) = first_bytes(payload, 14) {
        let output = first_str(view, 4).map(str::to_owned);
        return Some((
            Outcome { title: "view_file", kind: kind_of("view_file"), exit_nonzero: false },
            output,
        ));
    }
    if let Some(write) = first_bytes(payload, 23) {
        let output = first_str(write, 1).map(|path| format!("wrote {path}"));
        return Some((
            Outcome { title: "write_to_file", kind: kind_of("write_to_file"), exit_nonzero: false },
            output,
        ));
    }
    None
}
