// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Classification of Claude Code's JSONL records (Codeg `src-tauri/src/parsers/claude.rs`, lines 16-36,
//! 222-285, 720-816, 838-902, 1100-1137, 3011-3130, 3596-3618 and 4112-4139).

use serde_json::Value;

use crate::meta::TokenUsage;
use crate::text::{strip_tag_blocks, tag_content, truncate_chars};

/// Tags Claude Code injects into user records for the model; they are never what the user typed.
const SYSTEM_TAGS: &[&str] = &[
    "system-reminder",
    "local-command-caveat",
    "command-name",
    "command-message",
    "command-args",
    "local-command-stdout",
    "local-command-stderr",
    "user-prompt-submit-hook",
    "task-notification",
    "fast_mode_info",
];

/// What Claude Code writes as the whole content of a user record when a turn is interrupted.
const INTERRUPT_MARKERS: [&str; 2] =
    ["[Request interrupted by user]", "[Request interrupted by user for tool use]"];

/// Opening of the summary Claude Code writes back as a user record after a compaction.
const CONTINUATION_PREFIX: &str = "This session is being continued from a previous conversation";

/// The string at a JSON pointer, if present and not blank.
pub(super) fn str_at<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value.pointer(pointer).and_then(Value::as_str).filter(|text| !text.trim().is_empty())
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// `isMeta` records are context for the model (caveats, expanded slash commands), not conversation.
pub(super) fn is_meta(record: &Value) -> bool {
    flag(record, "isMeta")
}

/// A user record that only says the turn was interrupted. Byte-exact on purpose: a message that quotes the
/// phrase is still a message.
pub(super) fn is_interrupt_marker(record: &Value) -> bool {
    let text = match record.pointer("/message/content") {
        Some(Value::String(text)) => text.as_str(),
        Some(Value::Array(blocks)) => match blocks.as_slice() {
            [block] if block.get("type").and_then(Value::as_str) == Some("text") => {
                block.get("text").and_then(Value::as_str).unwrap_or_default()
            }
            _ => return false,
        },
        _ => return false,
    };
    INTERRUPT_MARKERS.contains(&text)
}

/// The summary a compaction wrote back as a user record; it is addressed to the model.
pub(super) fn is_compact_summary(record: &Value) -> bool {
    if flag(record, "isCompactSummary") {
        return true;
    }
    let first_text = match record.pointer("/message/content") {
        Some(Value::String(text)) => Some(text.as_str()),
        Some(Value::Array(blocks)) => {
            blocks.iter().find_map(|block| block.get("text").and_then(Value::as_str))
        }
        _ => None,
    };
    first_text.is_some_and(|text| text.trim_start().starts_with(CONTINUATION_PREFIX))
}

/// Placeholder assistant records for local commands use the model `<synthetic>`.
pub(super) fn is_synthetic(record: &Value) -> bool {
    record.pointer("/message/model").and_then(Value::as_str) == Some("<synthetic>")
}

/// The error text of a request that failed for good (`isApiErrorMessage` on a synthetic record).
pub(super) fn api_error_text(record: &Value) -> Option<String> {
    if !flag(record, "isApiErrorMessage") {
        return None;
    }
    let text: String = match record.pointer("/message/content")? {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => {
            blocks.iter().filter_map(|block| block.get("text").and_then(Value::as_str)).collect()
        }
        _ => return None,
    };
    (!text.trim().is_empty()).then_some(text)
}

/// The prompt of a message the user sent while a turn was running, which Claude Code folds into that turn as a
/// `queued_command` attachment. Only human origins count; task notifications and peer messages do not.
pub(super) fn queued_human_prompt(record: &Value) -> Option<&Value> {
    let attachment = record.get("attachment")?;
    if attachment.get("type").and_then(Value::as_str) != Some("queued_command")
        || attachment.get("commandMode").and_then(Value::as_str) != Some("prompt")
        || is_meta(attachment)
    {
        return None;
    }
    let human = match attachment.get("origin").filter(|origin| !origin.is_null()) {
        Some(origin) => origin.get("kind").and_then(Value::as_str) == Some("human"),
        None => flag(attachment, "humanTurn"),
    };
    human.then(|| attachment.get("prompt")).flatten()
}

/// A slash command as the user typed it (`/init some args`), rebuilt from its command tags.
pub(super) fn slash_command_display(text: &str) -> Option<String> {
    let name = tag_content(text, "command-name").filter(|name| name.starts_with('/'))?;
    Some(match tag_content(text, "command-args") {
        Some(args) => format!("{name} {args}"),
        None => name.to_owned(),
    })
}

/// User text without injected tag blocks, trimmed; `None` when nothing is left.
pub(super) fn clean_user_text(text: &str) -> Option<String> {
    let cleaned = strip_tag_blocks(text, SYSTEM_TAGS);
    let trimmed = cleaned.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// A stored title as it should be shown: trimmed, without the `[archived] ` markers some IDE integrations prepend,
/// at most 100 characters.
pub(super) fn displayed_title(raw: &str) -> Option<String> {
    let mut visible = raw.trim();
    while let Some(rest) = visible.strip_prefix("[archived]") {
        let title = rest.trim_start_matches([' ', '\t', '\n', '\r', '\u{0B}', '\u{0C}']);
        if title.len() == rest.len() || title.trim().is_empty() {
            break;
        }
        visible = title.trim();
    }
    (!visible.is_empty()).then(|| truncate_chars(visible, crate::text::TITLE_MAX_CHARS))
}

/// The usage block of an assistant record (Anthropic's field names).
pub(super) fn usage_of(record: &Value) -> Option<TokenUsage> {
    let usage = record.pointer("/message/usage")?;
    let count = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
    Some(TokenUsage {
        input_tokens: count("input_tokens"),
        output_tokens: count("output_tokens"),
        cache_read_tokens: count("cache_read_input_tokens"),
        cache_write_tokens: count("cache_creation_input_tokens"),
    })
}

/// The text of a `tool_result` block: a string, or the text blocks of an array (images become `[image]`).
pub(super) fn tool_result_text(block: &Value) -> String {
    match block.get("content") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| match part.get("type").and_then(Value::as_str) {
                Some("text") => part.get("text").and_then(Value::as_str).map(str::to_owned),
                Some("image") => Some("[image]".to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}
