//! Markdown to HTML. Raw HTML in the source is shown as text, never as markup.

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd, html};

/// A piece of a Markdown document: rendered HTML for prose, or the raw text of a code block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    /// Prose as HTML that is safe to insert into the page.
    Prose(String),
    /// A fenced or indented code block. `code` is unescaped text; the view escapes it.
    Code {
        /// First word of the info string, empty when the block has none.
        language: String,
        /// The block's text, without the fences.
        code: String,
    },
}

fn options() -> Options {
    Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES
}

/// Renders Markdown to an HTML string that is safe to insert into the page.
///
/// Guarantees: raw HTML in the source comes out escaped; links carry `rel="noopener noreferrer"` and
/// `target="_blank"`; a link whose scheme is not `http`, `https` or `mailto` is rendered with a `#` target.
#[must_use]
pub fn render(markdown: &str) -> String {
    let mut out = String::new();
    html::push_html(&mut out, Parser::new_ext(markdown, options()).map(map_event));
    out
}

/// Splits Markdown into prose and code blocks, in document order. Prose segments are rendered exactly as
/// [`render`] renders them.
#[must_use]
pub fn segments(markdown: &str) -> Vec<Segment> {
    let mut out = Vec::new();
    let mut prose: Vec<Event<'_>> = Vec::new();
    let mut code: Option<(String, String)> = None;
    for event in Parser::new_ext(markdown, options()) {
        match event {
            Event::Start(Tag::CodeBlock(kind)) => {
                flush_prose(&mut prose, &mut out);
                let language = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or_default().to_owned()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                code = Some((language, String::new()));
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some((language, text)) = code.take() {
                    out.push(Segment::Code { language, code: text });
                }
            }
            Event::Text(text) if code.is_some() => {
                if let Some((_, buffer)) = code.as_mut() {
                    buffer.push_str(&text);
                }
            }
            other => prose.push(map_event(other)),
        }
    }
    flush_prose(&mut prose, &mut out);
    out
}

/// Renders the pending prose events into one segment, unless they produce no visible markup.
fn flush_prose(prose: &mut Vec<Event<'_>>, out: &mut Vec<Segment>) {
    if prose.is_empty() {
        return;
    }
    let mut html_text = String::new();
    html::push_html(&mut html_text, prose.drain(..));
    if !html_text.trim().is_empty() {
        out.push(Segment::Prose(html_text));
    }
}

/// Applies the safety rules to one event: raw HTML becomes text, links get `rel`, `target` and a checked `href`.
fn map_event(event: Event<'_>) -> Event<'_> {
    match event {
        Event::Html(raw) | Event::InlineHtml(raw) => Event::Text(raw),
        Event::Start(Tag::Link { dest_url, .. }) => Event::Html(link_open(&dest_url).into()),
        Event::End(TagEnd::Link) => Event::Html("</a>".into()),
        other => other,
    }
}

/// Escapes text for use in HTML element content or a double-quoted attribute.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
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

fn link_open(dest: &str) -> String {
    let href = if is_safe_href(dest) { escape(dest) } else { "#".to_owned() };
    format!("<a href=\"{href}\" rel=\"noopener noreferrer\" target=\"_blank\">")
}

/// A destination is safe when it has no scheme or uses one of the allowed schemes.
fn is_safe_href(dest: &str) -> bool {
    let trimmed = dest.trim();
    match trimmed.find(':') {
        Some(colon) if !trimmed[..colon].contains(['/', '?', '#']) => {
            matches!(trimmed[..colon].to_ascii_lowercase().as_str(), "http" | "https" | "mailto")
        }
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_html_is_escaped() {
        let html = render("<script>alert(1)</script>\n\nhi <img src=x onerror=alert(2)>");
        assert!(!html.contains("<script"), "{html}");
        assert!(!html.contains("<img"), "{html}");
        assert!(html.contains("&lt;script&gt;"), "{html}");
        assert!(html.contains("&lt;img"), "{html}");
    }

    #[test]
    fn code_blocks_keep_the_language_class() {
        let html = render("```rust\nlet x = 1 < 2;\n```\n");
        assert!(html.contains("<pre><code class=\"language-rust\">"), "{html}");
        assert!(html.contains("1 &lt; 2"), "{html}");
    }

    #[test]
    fn links_get_rel_and_target() {
        let html = render("[docs](https://example.com/a?b=1&c=2)");
        assert!(html.contains("rel=\"noopener noreferrer\""), "{html}");
        assert!(html.contains("target=\"_blank\""), "{html}");
        assert!(html.contains("href=\"https://example.com/a?b=1&amp;c=2\""), "{html}");
        assert!(html.contains(">docs</a>"), "{html}");
    }

    #[test]
    fn script_urls_are_not_rendered_as_links() {
        let html = render("[x](javascript:alert(1)) and [y](JaVaScRiPt:alert(2))");
        assert!(!html.to_ascii_lowercase().contains("javascript:"), "{html}");
        assert!(html.contains("href=\"#\""), "{html}");
    }

    #[test]
    fn escape_covers_all_special_characters() {
        assert_eq!(escape("<a href='x'>&\"</a>"), "&lt;a href=&#39;x&#39;&gt;&amp;&quot;&lt;/a&gt;");
    }
}
