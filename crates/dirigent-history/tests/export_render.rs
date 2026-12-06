//! Markdown and HTML renderers of a transcript (docs/plans/P2-chat-tasks-1.md, CX5, tests 1 to 5).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use dirigent_history::export::{render_html, render_markdown};
use dirigent_types::{MessageId, ToolCall, ToolCallId, ToolCallStatus, ToolKind, Transcript, TranscriptItem};
use pulldown_cmark::{Event, Parser};

fn user(id: &str, text: &str) -> TranscriptItem {
    TranscriptItem::UserMessage {
        id: MessageId(id.to_owned()),
        text: text.to_owned(),
        attachments: Vec::new(),
    }
}

fn agent(id: &str, text: &str) -> TranscriptItem {
    TranscriptItem::AgentMessage { id: MessageId(id.to_owned()), text: text.to_owned() }
}

fn tool(id: &str, title: &str, raw_input: Option<serde_json::Value>) -> TranscriptItem {
    TranscriptItem::ToolCall(ToolCall {
        id: ToolCallId(id.to_owned()),
        title: title.to_owned(),
        kind: ToolKind::Execute,
        status: ToolCallStatus::Completed,
        content: Vec::new(),
        locations: Vec::new(),
        raw_input,
    })
}

fn transcript(items: Vec<TranscriptItem>) -> Transcript {
    Transcript { items }
}

/// Test 1: three items, each message text appears once, in order.
#[test]
fn markdown_holds_each_message_once_in_order() {
    let t = transcript(vec![
        user("u1", "first question about parsers"),
        agent("a1", "second answer about lexers"),
        tool("c1", "run the test suite", None),
    ]);
    let md = render_markdown("Session title", &t);
    let a = md.find("first question about parsers").expect("user text present");
    let b = md.find("second answer about lexers").expect("agent text present");
    let c = md.find("run the test suite").expect("tool name present");
    assert!(a < b && b < c, "order is wrong:\n{md}");
    assert_eq!(md.matches("first question about parsers").count(), 1);
    assert_eq!(md.matches("second answer about lexers").count(), 1);
    assert_eq!(md.matches("run the test suite").count(), 1);
}

/// Test 2: a script tag in message text is escaped in HTML and never appears raw.
#[test]
fn html_escapes_script_tags_in_message_text() {
    let t = transcript(vec![user("u1", "<script>alert(1)</script>")]);
    let html = render_html("Title", &t);
    assert!(html.contains("&lt;script&gt;"), "{html}");
    assert!(!html.contains("<script"), "{html}");
}

/// Test 2 (extra): attribute and URL payloads in the title and the text are escaped too.
#[test]
fn html_escapes_handlers_urls_and_unicode_tricks() {
    let t = transcript(vec![
        agent("a1", "<img src=x onerror=\"alert(1)\"> <a href=\"javascript:alert(1)\">x</a>"),
        tool("c1", "<svg onload=alert(1)>\u{202e}ok", None),
    ]);
    let html = render_html("<b onmouseover=alert(1)>T</b>", &t);
    assert!(!html.contains("<img"), "{html}");
    assert!(!html.contains("<a href"), "{html}");
    assert!(!html.contains("<svg"), "{html}");
    assert!(!html.contains("<b onmouseover"), "{html}");
    assert!(!html.contains("<script"), "{html}");
    assert!(html.contains("&lt;img src=x onerror=&quot;alert(1)&quot;&gt;"), "{html}");
}

/// Test 3: backtick runs are escaped, and the Markdown output has no raw HTML node when parsed.
#[test]
fn markdown_backticks_do_not_form_raw_html() {
    let t = transcript(vec![agent("a1", "code ```` <b>bold</b> `x` end")]);
    let md = render_markdown("Title", &t);
    assert!(md.contains("\\`"), "backticks not escaped:\n{md}");
    let raw_html =
        Parser::new(&md).filter(|event| matches!(event, Event::Html(_) | Event::InlineHtml(_))).count();
    assert_eq!(raw_html, 0, "raw HTML node in:\n{md}");
}

/// Test 4: a tool input with a secret value is written by neither renderer.
#[test]
fn tool_input_is_not_exported() {
    let input = serde_json::json!({ "command": "curl", "api_key": "SECRET-TEST-VALUE" });
    let t = transcript(vec![tool("c1", "fetch data", Some(input))]);
    assert!(!render_markdown("Title", &t).contains("SECRET-TEST-VALUE"));
    assert!(!render_html("Title", &t).contains("SECRET-TEST-VALUE"));
}

/// Test 5: an empty transcript renders a valid document with the title only.
#[test]
fn empty_transcript_renders_title_only() {
    let t = Transcript::new();
    let md = render_markdown("Empty one", &t);
    assert_eq!(md.trim(), "# Empty one");
    let html = render_html("Empty one", &t);
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.contains("<title>Empty one</title>"));
    assert!(html.contains("<h1>Empty one</h1>"));
    assert!(html.trim_end().ends_with("</html>"));
    assert!(html.contains("content=\"default-src 'none'; style-src 'unsafe-inline'\""));
}
