// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Text cleanup for `OpenClaw` messages (Codeg `openclaw.rs` lines 20-120). Codeg uses four regular expressions; they
//! are written out here as plain string code so the crate needs no regex dependency.

use std::path::Path;

/// The header `OpenClaw` writes before a sender block.
const SENDER_HEAD: &str = "Sender (untrusted metadata):";

/// The marker `OpenClaw` puts in front of its replies; it is not part of the reply.
const REPLY_MARKER: &str = "[[reply_to_current]] ";

/// The prefix that names the working directory of a user message.
const WORKING_DIR: &str = "[Working directory:";

/// Removes the metadata `OpenClaw` prepends to user text: a sender block, a `[timestamp]` and a working-directory
/// tag, in that order. Text without them is returned trimmed.
#[must_use]
pub(super) fn strip_user_prefix(text: &str) -> String {
    let text = strip_sender_block(text);
    let text = leading_bracket(text).unwrap_or(text);
    let text = if text.starts_with(WORKING_DIR) { leading_bracket(text).unwrap_or(text) } else { text };
    text.trim().to_owned()
}

/// Removes `Sender (untrusted metadata):` followed by a fenced block that holds no backtick. Text that does not
/// match the pattern is returned unchanged.
fn strip_sender_block(text: &str) -> &str {
    let Some(rest) = text.strip_prefix(SENDER_HEAD) else { return text };
    let Some(body) = rest.trim_start().strip_prefix("```") else { return text };
    match body.find("```") {
        Some(end) if !body[..end].contains('`') => body[end + 3..].trim_start(),
        _ => text,
    }
}

/// For text that starts with `[...]` on one line, the text after the closing bracket, leading white space removed.
fn leading_bracket(text: &str) -> Option<&str> {
    if !text.starts_with('[') {
        return None;
    }
    let close = text.find(']')?;
    if text[..close].contains('\n') {
        return None;
    }
    Some(text[close + 1..].trim_start())
}

/// The working directory named by `[Working directory: …]` anywhere in `text`, with `~/` expanded when `home` is
/// known. `None` when the tag is missing or empty.
#[must_use]
pub(super) fn working_dir(text: &str, home: Option<&Path>) -> Option<String> {
    let start = text.find(WORKING_DIR)? + WORKING_DIR.len();
    let end = text[start..].find(']')? + start;
    let raw = text[start..end].trim();
    if raw.is_empty() {
        return None;
    }
    match (raw.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => Some(home.join(rest).to_string_lossy().into_owned()),
        _ => Some(raw.to_owned()),
    }
}

/// An assistant text block without the reply marker.
#[must_use]
pub(super) fn strip_reply_marker(text: &str) -> &str {
    text.strip_prefix(REPLY_MARKER).unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_are_removed_in_order() {
        let text = "Sender (untrusted metadata):\n```json\n{\"id\": 1}\n```\n[Tue 2026-03-03 10:00] [Working directory: /x] hi";
        assert_eq!(strip_user_prefix(text), "hi");
        assert_eq!(strip_user_prefix("[Mon] do it"), "do it");
        assert_eq!(strip_user_prefix("plain"), "plain");
    }

    #[test]
    fn unmatched_prefixes_stay() {
        assert_eq!(
            strip_user_prefix("Sender (untrusted metadata): no fence"),
            "Sender (untrusted metadata): no fence"
        );
        assert_eq!(strip_user_prefix("[no close"), "[no close");
        assert_eq!(strip_user_prefix("[a\nb] text"), "[a\nb] text");
    }

    #[test]
    fn working_dir_is_found_and_expanded() {
        assert_eq!(working_dir("x [Working directory: /srv/app] y", None).as_deref(), Some("/srv/app"));
        assert_eq!(
            working_dir("[Working directory: ~/proj]", Some(Path::new("/home/dev"))).as_deref(),
            Some("/home/dev/proj")
        );
        assert_eq!(working_dir("[Working directory: ~/proj]", None).as_deref(), Some("~/proj"));
        assert_eq!(working_dir("[Working directory:   ]", None), None);
        assert_eq!(working_dir("none", None), None);
    }

    #[test]
    fn reply_marker_is_removed_once() {
        assert_eq!(strip_reply_marker("[[reply_to_current]] ok"), "ok");
        assert_eq!(
            strip_reply_marker("[[reply_to_current]] [[reply_to_current]] ok"),
            "[[reply_to_current]] ok"
        );
    }
}
