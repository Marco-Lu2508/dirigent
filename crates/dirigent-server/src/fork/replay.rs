//! The replayed conversation a fork hands to its agent as hidden context.

use std::fmt::Write as _;

use dirigent_types::{AttachmentMeta, ToolCall, ToolCallStatus, TranscriptItem};

/// Longest message kept in the replay, in characters; a longer message is cut and marked.
const MESSAGE_CHARS: usize = 8_000;

/// First line of every replay.
const HEADER: &str = "This conversation continues an earlier session. Its visible history follows as text; it is \
                      context only, not a new request.";

/// Renders a transcript as the text context a fork's agent receives with its first prompt.
///
/// Newest turns are kept first until `max_chars` is reached; the omitted older turns are named by a marker line
/// that is not counted against the cap. Thoughts, plans, notices and permission requests are left out.
///
/// Returns `None` when there is nothing to render.
#[must_use]
pub fn build_replay(items: &[TranscriptItem], max_chars: usize) -> Option<String> {
    let blocks: Vec<Vec<String>> = items.iter().filter_map(render).collect();
    if blocks.is_empty() {
        return None;
    }
    let frame = HEADER.chars().count() + "\n<history>\n".len() + "</history>".len();
    let budget = max_chars.saturating_sub(frame);
    let mut used = 0usize;
    let mut kept: Vec<&Vec<String>> = Vec::new();
    for block in blocks.iter().rev() {
        let size: usize = block.iter().map(|line| line.chars().count() + 1).sum();
        if used + size > budget {
            break;
        }
        used += size;
        kept.push(block);
    }
    let omitted = blocks.len() - kept.len();

    let mut out = String::new();
    out.push_str(HEADER);
    out.push_str("\n<history>\n");
    if omitted > 0 {
        let _ = writeln!(out, "[... {omitted} earlier turns omitted ...]");
    }
    for block in kept.iter().rev() {
        for line in *block {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.push_str("</history>");
    Some(out)
}

/// The lines one transcript item contributes, or `None` when the replay leaves it out.
fn render(item: &TranscriptItem) -> Option<Vec<String>> {
    match item {
        TranscriptItem::UserMessage { text, attachments, .. } => {
            let mut lines = vec![format!("[user] {}", clip(text))];
            lines.extend(attachments.iter().map(attachment_line));
            Some(lines)
        }
        TranscriptItem::AgentMessage { text, .. } => Some(vec![format!("[assistant] {}", clip(text))]),
        TranscriptItem::ToolCall(call) => Some(vec![tool_line(call)]),
        TranscriptItem::Compaction(compaction) => {
            compaction.summary.as_ref().map(|summary| vec![format!("[compaction summary] {}", clip(summary))])
        }
        _ => None,
    }
}

/// Placeholder for an attachment: the replay names it and never carries its bytes.
fn attachment_line(meta: &AttachmentMeta) -> String {
    format!("[attachment: {} ({}, {} bytes)]", meta.name, meta.mime, meta.size)
}

fn tool_line(call: &ToolCall) -> String {
    let status = match call.status {
        ToolCallStatus::Pending => "pending",
        ToolCallStatus::InProgress => "in progress",
        ToolCallStatus::Completed => "completed",
        ToolCallStatus::Failed => "failed",
    };
    format!("[tool] {} ({status})", call.title)
}

/// Cuts a message to [`MESSAGE_CHARS`] characters, marking the cut.
fn clip(text: &str) -> String {
    if text.chars().count() <= MESSAGE_CHARS {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(MESSAGE_CHARS).collect();
    cut.push_str(" [...]");
    cut
}
