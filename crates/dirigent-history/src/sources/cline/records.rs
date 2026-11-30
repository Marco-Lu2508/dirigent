// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Cline message records: one entry of a `messages.json` file (or of a legacy `api_conversation_history.json`),
//! the visibility Cline gives it, and the cleanup of what the user typed. Ported from Codeg's `ClineParser` record
//! shapes (`src-tauri/src/parsers/cline.rs`, lines 38-218 and 1144-1600), reduced to what Dirigent shows.

use serde_json::Value;

use crate::meta::TokenUsage;
use crate::timestamp::value_ms;

/// The prompt Cline sends by itself after a mode switch; cline's own replay drops it, so does this source.
const ACT_MODE_CONTINUATION_PROMPT: &str =
    "The user approved switching to act mode. Continue with the approved plan now.";

/// Wrappers around what the user typed, in 3.x and pre-3.x form. Their contents are the user's words.
const USER_TAGS: [&str; 4] = ["user_input", "user_command", "task", "feedback"];

/// Wrappers around machinery Cline adds for the model; removed with their contents.
const DROPPED_TAGS: [&str; 2] = ["environment_details", "mode_notice"];

/// What a message shows as in the transcript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Visibility {
    /// A user or assistant message, shown by its role.
    Shown,
    /// Machinery Cline keeps out of every transcript it shows (hook context, status lines, display-only records).
    Hidden,
    /// A failed run recorded for display; shown as an error notice with this text.
    Error(String),
    /// The compaction summary; shown as the compaction notice.
    Compaction,
}

/// One message, read tolerantly: unknown fields are ignored, a missing role makes the record unusable.
#[derive(Debug, Clone)]
pub(super) struct Msg {
    pub(super) role: String,
    pub(super) content: Value,
    pub(super) ts: Option<i64>,
    pub(super) model: Option<String>,
    pub(super) usage: Option<TokenUsage>,
    pub(super) visibility: Visibility,
}

/// Parses one message object. `legacy` selects the pre-3.x shape of `modelInfo` and `metrics`.
pub(super) fn parse_msg(value: &Value, legacy: bool) -> Option<Msg> {
    let role = value.get("role")?.as_str()?.to_owned();
    let content = value.get("content").cloned().unwrap_or(Value::Null);
    let metadata = value.get("metadata").unwrap_or(&Value::Null);
    let model_key = if legacy { "/modelInfo/modelId" } else { "/modelInfo/id" };
    let model = str_field_at(value, model_key);
    let usage = if legacy { legacy_usage(value) } else { v3_usage(value) };
    let visibility = visibility_of(&content, metadata);
    Some(Msg { role, content, ts: value.get("ts").and_then(value_ms), model, usage, visibility })
}

/// `metrics` of a 3.x message: camelCase counts, one set per model request.
fn v3_usage(value: &Value) -> Option<TokenUsage> {
    let metrics = value.get("metrics")?;
    Some(TokenUsage {
        input_tokens: count(metrics, "inputTokens"),
        output_tokens: count(metrics, "outputTokens"),
        cache_read_tokens: count(metrics, "cacheReadTokens"),
        cache_write_tokens: count(metrics, "cacheWriteTokens"),
    })
}

/// `metrics.tokens` of a pre-3.x message. Its `cached` count is reported as cache reads.
fn legacy_usage(value: &Value) -> Option<TokenUsage> {
    let tokens = value.pointer("/metrics/tokens")?;
    Some(TokenUsage {
        input_tokens: count(tokens, "prompt"),
        output_tokens: count(tokens, "completion"),
        cache_read_tokens: count(tokens, "cached"),
        cache_write_tokens: 0,
    })
}

fn count(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn visibility_of(content: &Value, metadata: &Value) -> Visibility {
    if metadata.get("kind").and_then(Value::as_str) == Some("compaction_summary") {
        return Visibility::Compaction;
    }
    let display_only = metadata.get("displayOnly").and_then(Value::as_bool).unwrap_or(false);
    let display_role =
        metadata.get("displayRole").and_then(Value::as_str).map(|role| role.trim().to_lowercase());
    if display_only && display_role.as_deref() == Some("error") {
        return Visibility::Error(text_of(content));
    }
    if display_only || matches!(display_role.as_deref(), Some("system" | "status")) {
        return Visibility::Hidden;
    }
    Visibility::Shown
}

/// The text blocks of a message content (or the content itself when it is a string), joined by newlines.
pub(super) fn text_of(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// A non-blank string at `pointer`, trimmed.
pub(super) fn str_field_at(value: &Value, pointer: &str) -> Option<String> {
    value.pointer(pointer).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}

/// What the user typed in one message: the wrapped parts when Cline wrapped any, else the whole text. A message
/// that carried tool results (`allow_unwrapped` false) contributes only wrapped text, since its remainder is
/// Cline's bookkeeping. `None` when nothing is left or the text is Cline's act-mode prompt.
pub(super) fn user_prompt(text: &str, allow_unwrapped: bool) -> Option<String> {
    let mut rest = text.to_owned();
    for tag in DROPPED_TAGS {
        rest = take_blocks(&rest, tag).1;
    }
    let mut pieces = Vec::new();
    for tag in USER_TAGS {
        pieces.extend(take_blocks(&rest, tag).0);
    }
    let body = if !pieces.is_empty() {
        pieces.join("\n\n")
    } else if allow_unwrapped {
        rest
    } else {
        String::new()
    };
    let body = body.trim();
    (!body.is_empty() && body != ACT_MODE_CONTINUATION_PROMPT).then(|| body.to_owned())
}

/// Removes every `<name ...>body</name>` block from `text`, returning the trimmed bodies and the remaining text.
/// Only `<name>` or `<name ` (followed by an attribute) opens a block, so `<name_other>` is left alone. An opening
/// tag without its closing tag stays as written. The remainder always shrinks, so the loop ends.
fn take_blocks(text: &str, name: &str) -> (Vec<String>, String) {
    let open = format!("<{name}");
    let close = format!("</{name}>");
    let mut bodies = Vec::new();
    let mut kept = String::new();
    let mut rest = text;
    while let Some(start) = find_open(rest, &open) {
        let after_name = &rest[start + open.len()..];
        let Some(gt) = after_name.find('>') else { break };
        let inner_start = start + open.len() + gt + 1;
        let Some(close_at) = rest[inner_start..].find(&close) else { break };
        let inner_end = inner_start + close_at;
        bodies.push(rest[inner_start..inner_end].trim().to_owned());
        kept.push_str(&rest[..start]);
        rest = &rest[inner_end + close.len()..];
    }
    kept.push_str(rest);
    (bodies, kept)
}

/// Byte offset of the first `open` in `text` whose next character ends the tag name.
fn find_open(text: &str, open: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(rel) = text[from..].find(open) {
        let at = from + rel;
        let next = text[at + open.len()..].chars().next();
        if next.is_some_and(|c| c == '>' || c.is_whitespace()) {
            return Some(at);
        }
        from = at + open.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapped_prompts_keep_only_the_wrapped_text() {
        let text =
            "<environment_details>cwd</environment_details><user_input mode=\"act\">fix it</user_input>";
        assert_eq!(user_prompt(text, true).as_deref(), Some("fix it"));
        assert_eq!(user_prompt("<mode_notice>x</mode_notice>", true), None);
        assert_eq!(user_prompt("plain words", true).as_deref(), Some("plain words"));
        assert_eq!(user_prompt("plain words", false), None);
        assert_eq!(
            user_prompt("<user_inputs>keep</user_inputs>", true).as_deref(),
            Some("<user_inputs>keep</user_inputs>")
        );
    }

    #[test]
    fn act_mode_prompt_and_unclosed_tags_are_handled() {
        assert_eq!(user_prompt(ACT_MODE_CONTINUATION_PROMPT, true), None);
        assert_eq!(user_prompt("<task>open", true).as_deref(), Some("<task>open"));
    }
}
