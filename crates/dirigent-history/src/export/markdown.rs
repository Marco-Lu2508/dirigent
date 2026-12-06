//! Markdown rendering of a transcript. Message text is escaped so it cannot open raw HTML when the file is viewed
//! elsewhere.

use std::fmt::Write as _;

use dirigent_types::{NoticeLevel, ToolCall, ToolCallStatus, Transcript, TranscriptItem};

/// Renders `transcript` as a Markdown document headed by `title`.
///
/// Each message becomes its own section with a role heading. Tool calls become fenced cards that show the tool
/// name and status only; the tool input is never written.
#[must_use]
pub fn render_markdown(title: &str, transcript: &Transcript) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# {}\n", one_line(title));
    for item in &transcript.items {
        match item {
            TranscriptItem::UserMessage { text, .. } => section(&mut out, "User", text),
            TranscriptItem::AgentMessage { text, .. } => section(&mut out, "Assistant", text),
            TranscriptItem::Thought { text, .. } => section(&mut out, "Thought", text),
            TranscriptItem::Notice { level, text } => {
                section(&mut out, notice_heading(*level), text);
            }
            TranscriptItem::ToolCall(call) => tool_card(&mut out, call),
            _ => {}
        }
    }
    out
}

fn section(out: &mut String, heading: &str, text: &str) {
    let _ = writeln!(out, "## {heading}\n");
    let _ = writeln!(out, "{}\n", escape_text(text));
}

fn notice_heading(level: NoticeLevel) -> &'static str {
    match level {
        NoticeLevel::Info => "Notice",
        NoticeLevel::Warning => "Warning",
        NoticeLevel::Error => "Error",
    }
}

fn tool_card(out: &mut String, call: &ToolCall) {
    let status = match call.status {
        ToolCallStatus::Pending => "pending",
        ToolCallStatus::InProgress => "in progress",
        ToolCallStatus::Completed => "completed",
        ToolCallStatus::Failed => "failed",
    };
    let body = format!("{}\nstatus: {status}", call.title);
    let fence = fence_for(&body);
    let _ = writeln!(out, "## Tool call\n");
    let _ = writeln!(out, "{fence}text\n{body}\n{fence}\n");
}

/// A backtick fence longer than any backtick run in `body`, so the body cannot close it.
fn fence_for(body: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in body.chars() {
        if c == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    "`".repeat(longest.max(2) + 1)
}

/// Escapes a message so it renders as plain text: backslashes, backticks, `<` and `>` get a backslash in front.
/// `CommonMark` treats `\<` as a literal `<`, so no raw HTML node can form.
fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\\' | '`' | '<' | '>') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Collapses line breaks so a title stays on one heading line.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
