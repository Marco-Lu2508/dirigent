// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Classification and field reading of `CodeBuddy`'s `OpenAI`-Agents-style records (`Codeg`
//! `src-tauri/src/parsers/codebuddy.rs`: model 690-700, call ids 702-707, prompt text 722-735, text blocks 736-756,
//! reasoning 757-772, usage 916-934, arguments 946-964, output and error 1095-1181, injected records 1182-1199,
//! compaction 1201-1221). The helpers that `Codeg` takes from its Claude module are local copies here.

use dirigent_types::TranscriptItem;
use serde_json::Value;

use crate::meta::TokenUsage;
use crate::text::tag_content;
use crate::timestamp::value_ms;

/// Titles `CodeBuddy`'s titler writes when there was nothing to summarise; they are not shown as names.
const PLACEHOLDER_TITLES: [&str; 2] = ["(No content)", "/compact"];

/// Record kinds that carry conversation content and therefore define the session's time span.
#[must_use]
pub(super) fn is_content_record(kind: &str) -> bool {
    matches!(kind, "message" | "reasoning" | "function_call" | "function_call_result")
}

/// Epoch-millisecond `timestamp` of a record, when present and readable.
pub(super) fn record_ms(record: &Value) -> Option<i64> {
    record.get("timestamp").and_then(value_ms)
}

/// The display model of a record: `providerData.requestModelName`, else `providerData.model`.
pub(super) fn record_model(record: &Value) -> Option<String> {
    let data = record.get("providerData")?;
    ["requestModelName", "model"].into_iter().find_map(|key| {
        data.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .map(str::to_owned)
    })
}

/// The record's `cwd`, when it is non-empty.
pub(super) fn record_cwd(record: &Value) -> Option<String> {
    record.get("cwd").and_then(Value::as_str).filter(|cwd| !cwd.is_empty()).map(str::to_owned)
}

/// The tool call id a call and its result share (`callId`, else `id`).
pub(super) fn call_id(record: &Value) -> Option<String> {
    record
        .get("callId")
        .or_else(|| record.get("id"))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

/// The tool's name, `unknown` when the record does not give one.
pub(super) fn tool_name(record: &Value) -> &str {
    record.get("name").and_then(Value::as_str).filter(|name| !name.trim().is_empty()).unwrap_or("unknown")
}

/// `arguments` is a JSON string (or, defensively, an object). `Null` when it cannot be read.
pub(super) fn tool_arguments(record: &Value) -> Value {
    match record.get("arguments") {
        Some(Value::String(text)) => serde_json::from_str::<Value>(text).unwrap_or(Value::Null),
        Some(other) => other.clone(),
        None => Value::Null,
    }
}

/// Injected system messages (`providerData.isMeta`): task notifications, goal kick-offs, task reminders. They are
/// context for the model, never something the person typed.
#[must_use]
pub(super) fn is_injected(record: &Value) -> bool {
    flag(record.get("providerData"), "isMeta")
}

/// Whether a record is compaction bookkeeping rather than a message from the person or the agent.
#[must_use]
pub(super) fn is_compaction(record: &Value) -> bool {
    let Some(data) = record.get("providerData") else { return false };
    flag(Some(data), "isCompactInternal")
        || flag(Some(data), "isCompacted")
        || flag(Some(data), "isSummary")
        || data.get("compactType").is_some_and(Value::is_string)
        || data.get("agent").and_then(Value::as_str) == Some("compact")
}

/// The compaction boundary that holds the kept summary: it becomes the "Context compacted" notice.
#[must_use]
pub(super) fn is_compaction_boundary(record: &Value) -> bool {
    let data = record.get("providerData");
    (flag(data, "isCompacted") || flag(data, "isSummary"))
        && !flag(data, "isPtlRecovery")
        && !flag(data, "isMediaBodyRecovery")
}

/// The notice a compaction boundary turns into.
pub(super) fn compaction_notice() -> TranscriptItem {
    TranscriptItem::Notice { level: dirigent_types::NoticeLevel::Info, text: "Context compacted".into() }
}

fn flag(data: Option<&Value>, key: &str) -> bool {
    data.and_then(|data| data.get(key)).and_then(Value::as_bool) == Some(true)
}

/// Whether a text block is the note `CodeBuddy` adds after each image of a prompt (`<image_local_path>…`).
#[must_use]
pub(super) fn is_image_path_block(text: &str) -> bool {
    let text = text.trim();
    text.starts_with("<image_local_path>") && text.ends_with("</image_local_path>")
}

/// The texts of the `content` items of `item_type`, blank ones dropped, joined with a blank line.
pub(super) fn collect_text(record: &Value, item_type: &str) -> String {
    let Some(items) = record.get("content").and_then(Value::as_array) else { return String::new() };
    items
        .iter()
        .filter(|item| item.get("type").and_then(Value::as_str) == Some(item_type))
        .filter_map(|item| item.get("text").and_then(Value::as_str))
        .filter(|text| !text.trim().is_empty())
        .filter(|text| !(item_type == "input_text" && is_image_path_block(text)))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Reasoning text: `rawContent[].text`, falling back to `content[].text`; fragments are joined as they come.
pub(super) fn reasoning_text(record: &Value) -> String {
    for key in ["rawContent", "content"] {
        let Some(items) = record.get(key).and_then(Value::as_array) else { continue };
        let text: String = items.iter().filter_map(|item| item.get("text").and_then(Value::as_str)).collect();
        if !text.trim().is_empty() {
            return text;
        }
    }
    String::new()
}

/// What a prompt shows. A prompt that opens with `CodeBuddy`'s command tags is shown as the invocation (`/init args`),
/// the way `CodeBuddy`'s own replay shows it; the expansion written for the model is dropped.
pub(super) fn shown_user_text(text: String) -> String {
    let head = text.trim_start();
    let is_command = head.starts_with("<command-message>") || head.starts_with("<command-name>");
    if is_command && let Some(name) = tag_content(head, "command-name").filter(|name| name.starts_with('/')) {
        return match tag_content(head, "command-args") {
            Some(args) => format!("{name} {args}"),
            None => name.to_owned(),
        };
    }
    text
}

/// `CodeBuddy`'s generated placeholder titles, which are never shown as a session name.
#[must_use]
pub(super) fn is_placeholder_title(text: &str) -> bool {
    PLACEHOLDER_TITLES.contains(&text) || is_image_path_block(text)
}

/// The output text of a `function_call_result`: `output.text`, the raw `output` string, else
/// `providerData.toolResult.content` when it is a string. Empty when there is none.
pub(super) fn tool_output_text(record: &Value) -> String {
    let from_output = match record.get("output") {
        Some(Value::String(text)) => Some(text.as_str()),
        Some(output) => output.get("text").and_then(Value::as_str),
        None => None,
    };
    from_output
        .filter(|text| !text.is_empty())
        .or_else(|| record.pointer("/providerData/toolResult/content").and_then(Value::as_str))
        .unwrap_or_default()
        .to_owned()
}

/// Whether a tool result failed: `providerData.toolResult.error` is set, the status says so, or the output
/// starts with `Error:`. `CodeBuddy` reports tool failures in these fields while `status` can still read completed.
#[must_use]
pub(super) fn tool_failed(record: &Value) -> bool {
    let error_set = match record.pointer("/providerData/toolResult/error") {
        None | Some(Value::Null) => false,
        Some(Value::String(text)) => !text.trim().is_empty(),
        Some(_) => true,
    };
    let status_failed = record.get("status").and_then(Value::as_str).is_some_and(|status| {
        matches!(
            status.trim().to_ascii_lowercase().as_str(),
            "error" | "failed" | "failure" | "cancelled" | "canceled"
        )
    });
    let text_error = tool_output_text(record)
        .trim_start()
        .get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("error:"));
    error_set || status_failed || text_error
}

/// Token usage of one request, from `providerData.rawUsage`: cached prompt tokens are cache reads, the rest input.
#[must_use]
pub(super) fn usage_of(record: &Value) -> Option<TokenUsage> {
    let raw = record.pointer("/providerData/rawUsage")?;
    let prompt = first_u64(raw, &["prompt_tokens", "inputTokens", "input_tokens"]);
    let output = first_u64(raw, &["completion_tokens", "outputTokens", "output_tokens"]);
    let cached = ["prompt_tokens_details", "inputTokensDetails", "input_tokens_details"]
        .iter()
        .find_map(|key| raw.get(*key)?.get("cached_tokens").and_then(Value::as_u64))
        .unwrap_or(0);
    if prompt == 0 && output == 0 && cached == 0 {
        return None;
    }
    Some(TokenUsage {
        input_tokens: prompt.saturating_sub(cached),
        output_tokens: output,
        cache_read_tokens: cached,
        cache_write_tokens: 0,
    })
}

fn first_u64(raw: &Value, keys: &[&str]) -> u64 {
    keys.iter().find_map(|key| raw.get(*key).and_then(Value::as_u64)).unwrap_or(0)
}
