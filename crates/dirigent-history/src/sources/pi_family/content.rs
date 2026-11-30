// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Content blocks of pi-format messages: user prompts, assistant blocks and tool results, flattened to the text
//! Dirigent shows. Ported from Codeg's `user_content_text` (1340-1366), `assistant_content_blocks` (1395-1454) and
//! `tool_result_content_text` (1481-1511). Image blocks are shown as `[image]`; base64 data is never kept.

use serde_json::Value;

/// Text of a user `content` value: a plain string, or the text parts of an array joined with no separator (pi
/// joins them that way when it records the prompt). Image parts become `[image]` on their own line.
#[must_use]
pub fn user_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => {
            let mut out = String::new();
            for part in parts {
                if let Some(text) = part.as_str() {
                    out.push_str(text);
                } else {
                    match part.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            out.push_str(part.get("text").and_then(Value::as_str).unwrap_or_default());
                        }
                        Some("image") => out.push_str("\n[image]\n"),
                        _ => {}
                    }
                }
            }
            out
        }
        _ => String::new(),
    }
}

/// One block of an assistant message, in its original order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssistantBlock {
    /// Visible text.
    Text(String),
    /// Reasoning. pi spells its payload `thinking`, not `text`; `text` is read only as a fallback.
    Thinking(String),
    /// A tool call: its id, tool name and arguments.
    ToolCall { id: String, name: String, arguments: Value },
}

/// The blocks of an assistant `content` array. Unknown block kinds and empty text are dropped.
#[must_use]
pub fn assistant_blocks(content: Option<&Value>) -> Vec<AssistantBlock> {
    let Some(parts) = content.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut blocks = Vec::new();
    for part in parts {
        match part.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(text) = part.get("text").and_then(Value::as_str).filter(|t| !t.is_empty()) {
                    blocks.push(AssistantBlock::Text(text.to_owned()));
                }
            }
            Some("thinking") => {
                let text = part.get("thinking").or_else(|| part.get("text")).and_then(Value::as_str);
                if let Some(text) = text.filter(|t| !t.is_empty()) {
                    blocks.push(AssistantBlock::Thinking(text.to_owned()));
                }
            }
            Some("toolCall") => {
                let id = part.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
                let name = part.get("name").and_then(Value::as_str).unwrap_or("tool").to_owned();
                let arguments = part.get("arguments").cloned().unwrap_or(Value::Null);
                blocks.push(AssistantBlock::ToolCall { id, name, arguments });
            }
            _ => {}
        }
    }
    blocks
}

/// The text of a tool result's `content`: the text parts joined with no separator, as pi displays them. A bare
/// string is accepted too. `None` when there is no text at all.
#[must_use]
pub fn tool_result_text(content: &Value) -> Option<String> {
    if let Some(text) = content.as_str() {
        return (!text.is_empty()).then(|| text.to_owned());
    }
    let mut out = String::new();
    for part in content.as_array()? {
        if part.get("type").and_then(Value::as_str) == Some("text") {
            out.push_str(part.get("text").and_then(Value::as_str).unwrap_or_default());
        }
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn user_text_joins_parts_and_marks_images() {
        let parts = json!([{"type": "text", "text": "look"}, {"type": "image", "data": "AAAA"}]);
        assert_eq!(user_text(Some(&parts)), "look\n[image]\n");
        assert_eq!(user_text(Some(&json!("plain"))), "plain");
        assert_eq!(user_text(None), "");
    }

    #[test]
    fn thinking_reads_its_pi_field_and_unknown_blocks_are_dropped() {
        let content = json!([
            {"type": "thinking", "thinking": "hmm"},
            {"type": "text", "text": ""},
            {"type": "image", "data": "x"},
            {"type": "toolCall", "id": "call_1", "name": "read", "arguments": {"path": "a"}}
        ]);
        assert_eq!(
            assistant_blocks(Some(&content)),
            [
                AssistantBlock::Thinking("hmm".into()),
                AssistantBlock::ToolCall {
                    id: "call_1".into(),
                    name: "read".into(),
                    arguments: json!({"path": "a"})
                },
            ]
        );
    }

    #[test]
    fn tool_result_text_joins_text_blocks() {
        let content =
            json!([{"type": "text", "text": "a"}, {"type": "image"}, {"type": "text", "text": "b"}]);
        assert_eq!(tool_result_text(&content).as_deref(), Some("ab"));
        assert_eq!(tool_result_text(&json!([])), None);
        assert_eq!(tool_result_text(&json!("raw")).as_deref(), Some("raw"));
    }
}
