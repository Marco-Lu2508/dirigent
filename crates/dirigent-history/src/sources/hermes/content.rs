//! Message content as Hermes stores it: plain text, or the `\0json:` sentinel followed by an `OpenAI` content-part
//! array. Ported from Codeg's `decode_hermes_content` and `content_part_to_block` (hermes.rs 742-876), reduced to
//! text: every image becomes `[image]`, as `P1-hermes-interfaces.md` section 4.1 asks.

use serde_json::Value;

/// The prefix of a content value that holds a JSON array of content parts (Hermes' `_encode_content`).
pub(super) const CONTENT_JSON_PREFIX: &str = "\u{0}json:";

/// The text blocks of a stored content value, in order. Blank blocks are dropped.
pub(super) fn blocks(raw: Option<&str>) -> Vec<String> {
    let Some(text) = raw else { return Vec::new() };
    let Some(rest) = text.strip_prefix(CONTENT_JSON_PREFIX) else {
        return non_blank(text.trim()).into_iter().collect();
    };
    match serde_json::from_str::<Value>(rest) {
        Ok(Value::Array(parts)) => parts.iter().filter_map(part_text).collect(),
        // A literal that itself begins with the sentinel is stored as the sentinel plus a JSON string. It is text,
        // never parts: decoding it again would let a message choose its own structure.
        Ok(Value::String(literal)) => {
            non_blank(literal.trim_start_matches('\u{0}').trim()).into_iter().collect()
        }
        // Malformed after the sentinel: show the payload as text.
        _ => non_blank(rest.trim()).into_iter().collect(),
    }
}

/// The blocks of a content value joined with a blank line (user and assistant text).
pub(super) fn text(raw: Option<&str>) -> String {
    blocks(raw).join("\n\n")
}

/// The blocks of a content value joined with a single newline (tool output).
pub(super) fn output(raw: Option<&str>) -> String {
    blocks(raw).join("\n")
}

fn non_blank(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

/// One content part: a bare string, a `text` part, or an `image_url` part (always `[image]`). Other kinds are
/// ignored.
fn part_text(part: &Value) -> Option<String> {
    if let Some(text) = part.as_str() {
        return non_blank(text.trim());
    }
    match part.get("type").and_then(Value::as_str) {
        Some("text") => part.get("text").and_then(Value::as_str).and_then(|text| non_blank(text.trim())),
        Some("image_url") => part
            .get("image_url")
            .and_then(|image| image.get("url"))
            .and_then(Value::as_str)
            .map(|_| "[image]".to_owned()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_trimmed_and_blank_text_is_dropped() {
        assert_eq!(blocks(Some("  hello \n")), vec!["hello".to_owned()]);
        assert_eq!(blocks(Some("   ")), Vec::<String>::new());
        assert_eq!(blocks(None), Vec::<String>::new());
    }

    #[test]
    fn parts_join_with_blank_lines_and_images_become_placeholders() {
        let raw = "\u{0}json:[{\"type\":\"text\",\"text\":\"a\"},{\"type\":\"image_url\",\"image_url\":{\"url\":\"u\"}}]";
        assert_eq!(text(Some(raw)), "a\n\n[image]");
    }

    #[test]
    fn a_literal_sentinel_string_is_text_and_malformed_payload_is_shown() {
        // Stored as JSON, so the NUL is written as the escape `\u0000`.
        assert_eq!(text(Some("\u{0}json:\"\\u0000json:[1]\"")), "json:[1]");
        assert_eq!(text(Some("\u{0}json:[oops")), "[oops");
    }
}
