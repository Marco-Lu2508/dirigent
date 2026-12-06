//! HTML rendering of a transcript: one self-contained page, inline CSS, no script, every string escaped.

use std::fmt::Write as _;

use dirigent_types::{NoticeLevel, ToolCall, ToolCallStatus, Transcript, TranscriptItem};

/// Content-Security-Policy of the exported page: nothing loads, only inline styles apply.
const CSP: &str = "default-src 'none'; style-src 'unsafe-inline'";

/// Inline stylesheet of the page.
const STYLE: &str = "body{font-family:system-ui,sans-serif;max-width:52rem;margin:2rem auto;padding:0 1rem;\
color:#1d1d1f;background:#fff}h1{font-size:1.4rem}section{margin:1rem 0;padding:.6rem .8rem;border-radius:6px;\
border:1px solid #d0d0d6}.user{background:#f2f6ff}.agent{background:#fff}.thought{color:#555;font-style:italic}\
.notice{background:#fffbe6}.error{background:#ffecec}.tool{background:#f5f5f5;font-family:monospace}\
pre{white-space:pre-wrap;margin:0}.role{font-size:.8rem;color:#666;margin-bottom:.3rem}";

/// Renders `transcript` as one HTML page with `title` as its heading and title element.
///
/// Every string from the transcript and the title goes through [`escape`]. The page has no script and sets the
/// strict CSP as a meta tag. Tool-call inputs are left out.
#[must_use]
pub fn render_html(title: &str, transcript: &Transcript) -> String {
    let title = escape(title);
    let mut out = String::new();
    let _ = write!(
        out,
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
<meta http-equiv=\"Content-Security-Policy\" content=\"{CSP}\">\n\
<meta name=\"referrer\" content=\"no-referrer\">\n<title>{title}</title>\n<style>{STYLE}</style>\n\
</head>\n<body>\n<h1>{title}</h1>\n"
    );
    for item in &transcript.items {
        match item {
            TranscriptItem::UserMessage { text, .. } => message(&mut out, "user", "User", text),
            TranscriptItem::AgentMessage { text, .. } => message(&mut out, "agent", "Assistant", text),
            TranscriptItem::Thought { text, .. } => message(&mut out, "thought", "Thought", text),
            TranscriptItem::Notice { level, text } => {
                let (class, heading) = match level {
                    NoticeLevel::Info => ("notice", "Notice"),
                    NoticeLevel::Warning => ("notice", "Warning"),
                    NoticeLevel::Error => ("error", "Error"),
                };
                message(&mut out, class, heading, text);
            }
            TranscriptItem::ToolCall(call) => tool_card(&mut out, call),
            _ => {}
        }
    }
    out.push_str("</body>\n</html>\n");
    out
}

fn message(out: &mut String, class: &str, heading: &str, text: &str) {
    let _ = write!(
        out,
        "<section class=\"{class}\">\n<div class=\"role\">{heading}</div>\n<pre>{}</pre>\n</section>\n",
        escape(text)
    );
}

fn tool_card(out: &mut String, call: &ToolCall) {
    let status = match call.status {
        ToolCallStatus::Pending => "pending",
        ToolCallStatus::InProgress => "in progress",
        ToolCallStatus::Completed => "completed",
        ToolCallStatus::Failed => "failed",
    };
    let _ = write!(
        out,
        "<section class=\"tool\">\n<div class=\"role\">Tool call</div>\n<pre>{}\nstatus: {status}</pre>\n</section>\n",
        escape(&call.title)
    );
}

/// Escapes the five characters that are special in HTML text and attribute values.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}
