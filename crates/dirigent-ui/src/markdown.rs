//! Markdown to HTML. Raw HTML in the source is shown as text, never as markup.

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};

/// Renders Markdown to an HTML string that is safe to insert into the page.
///
/// Guarantees: raw HTML in the source comes out escaped; links carry `rel="noopener noreferrer"` and
/// `target="_blank"`; a link whose scheme is not `http`, `https` or `mailto` is rendered with a `#` target.
#[must_use]
pub fn render(markdown: &str) -> String {
    let parser = Parser::new_ext(markdown, Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES);
    let mut events = Vec::new();
    for event in parser {
        match event {
            Event::Html(raw) | Event::InlineHtml(raw) => events.push(Event::Text(raw)),
            Event::Start(Tag::Link { dest_url, .. }) => {
                events.push(Event::Html(link_open(&dest_url).into()));
            }
            Event::End(TagEnd::Link) => events.push(Event::Html("</a>".into())),
            other => events.push(other),
        }
    }
    let mut out = String::new();
    html::push_html(&mut out, events.into_iter());
    out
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
