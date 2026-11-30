// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Folds `OpenCode` message and part rows into a transcript, usage and the summary fields. Ported from Codeg's
//! message and part handling (`src-tauri/src/parsers/opencode.rs`, lines 352-860 and 2299-2349), reduced to the
//! mapping in `docs/plans/P1-history-parsers.md`.

use std::collections::HashMap;

use dirigent_types::{MessageId, NoticeLevel, SessionEventKind, Transcript, TranscriptItem};
use serde_json::Value;

use super::tools;
use crate::meta::{TokenUsage, push_unique_model};
use crate::text::title_from_text;

/// One message row: its id, creation time and decoded JSON.
pub(super) struct Message<'a> {
    /// The message id, which the part rows reference.
    pub(super) id: &'a str,
    /// Creation time, milliseconds since the Unix epoch.
    pub(super) time_ms: i64,
    /// The decoded `data` column.
    pub(super) data: &'a Value,
}

/// What one pass over a session produced.
#[derive(Debug, Default)]
pub(super) struct Folded {
    pub(super) transcript: Transcript,
    pub(super) first_prompt: Option<String>,
    pub(super) models: Vec<String>,
    pub(super) first_ms: Option<i64>,
    pub(super) last_ms: Option<i64>,
    pub(super) message_count: u32,
    pub(super) usage: TokenUsage,
}

/// What the previous part was, so adjacent text (or reasoning) parts join one transcript item.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Run {
    None,
    Text,
    Reasoning,
}

/// Folds the session's messages (in order) and their parts (grouped by message id).
pub(super) fn fold(messages: &[Message<'_>], parts: &HashMap<String, Vec<Value>>) -> Folded {
    let mut out = Folded::default();
    for message in messages {
        out.first_ms = Some(out.first_ms.map_or(message.time_ms, |first| first.min(message.time_ms)));
        out.last_ms = Some(out.last_ms.map_or(message.time_ms, |last| last.max(message.time_ms)));
        let message_parts = parts.get(message.id).map_or(&[][..], Vec::as_slice);
        match message.data.get("role").and_then(Value::as_str) {
            Some("user") => user_message(message, message_parts, &mut out),
            Some("assistant") => assistant_message(message, message_parts, &mut out),
            _ => {}
        }
    }
    out.message_count = count_messages(&out.transcript);
    out
}

fn user_message(message: &Message<'_>, parts: &[Value], out: &mut Folded) {
    let text = joined_text(parts);
    if text.is_empty() {
        return;
    }
    if out.first_prompt.is_none() {
        out.first_prompt = title_from_text(&text).map(|_| text.clone());
    }
    emit(
        out,
        &SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
            id: MessageId::new(message.id),
            text,
            attachments: Vec::new(),
        }),
    );
}

fn assistant_message(message: &Message<'_>, parts: &[Value], out: &mut Folded) {
    if let Some(model) = message.data.get("modelID").and_then(Value::as_str) {
        push_unique_model(&mut out.models, model);
    }
    add_usage(&mut out.usage, message.data.get("tokens"));
    let mut run = 0_u32;
    let mut previous = Run::None;
    for part in parts {
        match part.get("type").and_then(Value::as_str) {
            Some("text") => {
                let Some(text) = part_text(part) else { continue };
                // Adjacent text blocks of one response join one agent message, separated by a blank line.
                let continuing = previous == Run::Text;
                if !continuing {
                    run += 1;
                    previous = Run::Text;
                }
                let id = format!("{}#{run}", message.id);
                let chunk = if continuing { format!("\n\n{text}") } else { text.to_owned() };
                emit(out, &SessionEventKind::AgentMessageChunk { id: MessageId::new(id), text: chunk });
            }
            Some("reasoning") => {
                let Some(text) = part_text(part) else { continue };
                // Adjacent reasoning fragments join one thought, with no separator.
                if previous != Run::Reasoning {
                    run += 1;
                    previous = Run::Reasoning;
                }
                let id = format!("{}#t{run}", message.id);
                emit(out, &SessionEventKind::ThoughtChunk { id: MessageId::new(id), text: text.to_owned() });
            }
            Some("tool") => {
                previous = Run::None;
                for event in tools::tool_events(part) {
                    emit(out, &event);
                }
            }
            Some("compaction") => {
                previous = Run::None;
                emit(
                    out,
                    &SessionEventKind::ItemAdded(TranscriptItem::Notice {
                        level: NoticeLevel::Info,
                        text: "Context compacted".to_owned(),
                    }),
                );
            }
            Some("file") => {
                // A file attachment reads as its `@path` reference, as Codeg shows it (`extract_file_reference`).
                let Some(path) = file_reference(part) else { continue };
                let continuing = previous == Run::Text;
                if !continuing {
                    run += 1;
                    previous = Run::Text;
                }
                let id = format!("{}#{run}", message.id);
                let chunk = if continuing { format!("\n\n@{path}") } else { format!("@{path}") };
                emit(out, &SessionEventKind::AgentMessageChunk { id: MessageId::new(id), text: chunk });
            }
            // `patch` records OpenCode's snapshot diff of a step. It restates the edits already shown as tool
            // calls, so it is dropped, as Codeg's transcript drops it; unknown part types are dropped as well.
            _ => {}
        }
    }
    if let Some(error) = message.data.get("error").filter(|error| error.is_object()) {
        let text = error.get("name").and_then(Value::as_str).unwrap_or("Request failed").to_owned();
        emit(out, &SessionEventKind::ItemAdded(TranscriptItem::Notice { level: NoticeLevel::Error, text }));
    }
}

fn emit(out: &mut Folded, event: &SessionEventKind) {
    out.transcript.apply(event);
}

/// The `@path` reference a `file` part stands for: its source path, else its file name.
fn file_reference(part: &Value) -> Option<String> {
    part.get("source")
        .and_then(|source| source.get("path"))
        .and_then(Value::as_str)
        .or_else(|| part.get("filename").and_then(Value::as_str))
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
}

/// Text and file parts of one user message, joined with a blank line; a file reads as `@path`.
fn joined_text(parts: &[Value]) -> String {
    parts
        .iter()
        .filter_map(|part| match part.get("type").and_then(Value::as_str) {
            Some("text") => part_text(part).map(str::to_owned),
            Some("file") => file_reference(part).map(|path| format!("@{path}")),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n\n")
        .trim()
        .to_owned()
}

/// A part's `text`, when it is a string with something other than whitespace in it.
fn part_text(part: &Value) -> Option<&str> {
    part.get("text").and_then(Value::as_str).filter(|text| !text.trim().is_empty())
}

/// Adds one message's `tokens` object (`input`, `output`, `cache.read`, `cache.write`).
fn add_usage(usage: &mut TokenUsage, tokens: Option<&Value>) {
    let Some(tokens) = tokens else { return };
    let number = |value: Option<&Value>| value.and_then(Value::as_u64).unwrap_or(0);
    let cache = tokens.get("cache");
    // OpenCode stores the visible reply and the reasoning separately, but the provider bills both as output.
    let output = number(tokens.get("output")).saturating_add(number(tokens.get("reasoning")));
    usage.add(&TokenUsage {
        input_tokens: number(tokens.get("input")),
        output_tokens: output,
        cache_read_tokens: number(cache.and_then(|cache| cache.get("read"))),
        cache_write_tokens: number(cache.and_then(|cache| cache.get("write"))),
    });
}

/// Messages the list counts: user messages and agent messages.
fn count_messages(transcript: &Transcript) -> u32 {
    let count = transcript
        .items
        .iter()
        .filter(|item| {
            matches!(item, TranscriptItem::UserMessage { .. } | TranscriptItem::AgentMessage { .. })
        })
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}
