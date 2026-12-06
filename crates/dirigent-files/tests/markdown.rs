//! Acceptance tests of ED10: Markdown rendering with sanitising.
//!
//! Every output is checked as text: no `<script`, no event-handler attribute, no `javascript:` or `data:` scheme,
//! case-insensitive and after HTML-entity decoding. The corpus is built from short hand-written pieces.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::fs;
use std::path::PathBuf;

use dirigent_files::render_markdown;

/// Decodes the numeric and common named HTML entities that could hide a scheme or a tag.
fn decode_entities(s: &str) -> String {
    let named = [
        ("&colon;", ":"),
        ("&lpar;", "("),
        ("&rpar;", ")"),
        ("&Tab;", "\t"),
        ("&NewLine;", "\n"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&apos;", "'"),
        ("&amp;", "&"),
    ];
    let mut out = s.to_string();
    for (from, to) in named {
        out = out.replace(from, to);
    }
    let mut result = String::new();
    let mut rest = out.as_str();
    while let Some(pos) = rest.find("&#") {
        result.push_str(&rest[..pos]);
        let after = &rest[pos + 2..];
        let (radix, digits_start) = match after.strip_prefix(['x', 'X']) {
            Some(_) => (16, 1),
            None => (10, 0),
        };
        let digits: String = after[digits_start..].chars().take_while(|c| c.is_digit(radix)).collect();
        let consumed = digits_start + digits.len();
        match u32::from_str_radix(&digits, radix).ok().and_then(char::from_u32) {
            Some(c) if !digits.is_empty() => {
                result.push(c);
                rest = after[consumed..].strip_prefix(';').unwrap_or(&after[consumed..]);
            }
            _ => {
                result.push_str("&#");
                rest = after;
            }
        }
    }
    result.push_str(rest);
    result
}

/// True when some tag in the lowercased text carries an attribute named `on...` followed by `=`.
fn has_event_attribute(lower: &str) -> bool {
    let bytes = lower.as_bytes();
    (1..bytes.len()).any(|i| {
        if !(bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b'/') || !lower[i..].starts_with("on") {
            return false;
        }
        let letters = lower[i + 2..].bytes().take_while(u8::is_ascii_lowercase).count();
        letters >= 1 && lower[i + 2 + letters..].trim_start().starts_with('=')
    })
}

/// The text between each `<` and the next `>`, i.e. the content of every tag in `s`.
fn tag_bodies(s: &str) -> Vec<&str> {
    s.split('<').skip(1).filter_map(|t| t.split_once('>').map(|(body, _)| body)).collect()
}

/// Panics if the output could run script, load a `javascript:` URL, carry a `data:` URL in a tag, or open an
/// event handler. A `data:` string in running text is inert and is not a failure; see the corpus test.
fn assert_safe(out: &str) {
    let raw = out.to_ascii_lowercase();
    let decoded = decode_entities(out).to_ascii_lowercase();
    for text in [&raw, &decoded] {
        assert!(!text.contains("<script"), "script tag in {out:?}");
        assert!(!text.contains("</script"), "script close tag in {out:?}");
        assert!(!text.contains("javascript:"), "javascript: scheme in {out:?}");
        for tag in tag_bodies(text) {
            assert!(!tag.contains("data:"), "data: URL in tag {tag:?} of {out:?}");
            assert!(!has_event_attribute(tag), "event attribute in tag {tag:?} of {out:?}");
        }
    }
}

const CORPUS: &[&str] = &[
    "<script>alert(1)</script>",
    "<SCRIPT SRC=x></SCRIPT>",
    "<img src=x onerror=alert(1)>",
    "<img src=x OnError=alert(1)>",
    "<svg onload=alert(1)><script>alert(2)</script></svg>",
    "<iframe src=javascript:alert(1)></iframe>",
    "<a href=\"javascript:alert(1)\">x</a>",
    "<a href=\"&#106;avascript:alert(1)\">x</a>",
    "[x](javascript:alert(1))",
    "[x](JaVaScRiPt:alert(1))",
    "[x](&#106;avascript:alert(1))",
    "[x](&#x6A;avascript:alert(1))",
    "[x](java\tscript:alert(1))",
    "[x](<javascript:alert(1)>)",
    "[x](vbscript:msgbox)",
    "[x](data:text/html;base64,PHNjcmlwdD4=)",
    "![a](data:image/svg+xml;base64,PHN2Zz4=)",
    "![a](data:text/html,<script>alert(1)</script>)",
    "![s](data:image/svg+xml,<svg onload=alert(1)>)",
    "![a](javascript:alert(1))",
    "[x](https://example.com \"t\" onclick=alert(1))",
    "<div onmouseover=alert(1)>hover</div>",
    "<p onclick = \"alert(1)\">x</p>",
];

#[test]
// Test 1: a level-one heading renders exactly.
fn heading_renders_exactly() {
    assert_eq!(render_markdown("# Title"), "<h1>Title</h1>\n");
}

// Test 2: raw script is dropped; no script tag survives in any form.
#[test]
fn raw_script_never_becomes_a_tag() {
    let out = render_markdown("<script>alert(1)</script>");
    assert!(!out.to_ascii_lowercase().contains("<script"), "{out:?}");
    assert!(!out.to_ascii_lowercase().contains("</script"), "{out:?}");
    assert_safe(&out);
}

// Test 3: raw image with an onerror attribute loses the handler.
#[test]
fn raw_event_handler_is_dropped() {
    let out = render_markdown("<img src=x onerror=alert(1)>");
    assert!(!out.to_ascii_lowercase().contains("onerror"), "{out:?}");
    assert_safe(&out);
}

// Test 4: a javascript: link keeps its text and loses its href.
#[test]
fn javascript_link_loses_href() {
    let out = render_markdown("[x](javascript:alert(1))");
    assert!(out.contains(">x</a>"), "{out:?}");
    assert!(!out.contains("href"), "{out:?}");
    assert!(!out.to_ascii_lowercase().contains("javascript:"), "{out:?}");
}

// Test 5: a data: image source is removed.
#[test]
fn data_image_is_removed() {
    let out = render_markdown("![a](data:image/svg+xml;base64,PHN2Zz4=)");
    assert!(!out.to_ascii_lowercase().contains("data:"), "{out:?}");
    assert!(!out.contains("<img src"), "{out:?}");
    assert_safe(&out);
}

// Test 6: tables render; task markers become checkbox text, because the policy removes `input`.
#[test]
fn table_and_task_list_render() {
    let out = render_markdown("| a | b |\n|---|---|\n| 1 | 2 |\n\n- [x] done\n- [ ] todo\n");
    assert!(out.contains("<table>"), "{out:?}");
    assert!(out.contains("[x] done"), "{out:?}");
    assert!(out.contains("[ ] todo"), "{out:?}");
    assert!(!out.contains("<input"), "{out:?}");
}

// Test 7: a 3 MiB source is cut and marked as truncated.
#[test]
fn oversized_source_is_truncated() {
    let big = "word ".repeat(3 * 1024 * 1024 / 5);
    let out = render_markdown(&big);
    assert!(out.contains("(preview truncated)"), "no truncation note");
    assert!(out.len() < 2 * 1024 * 1024 + 1024, "output too large: {}", out.len());
}

// Adversarial corpus: every piece is rendered alone and inside a paragraph, and each output is checked.
#[test]
fn adversarial_corpus_is_safe() {
    for piece in CORPUS {
        assert_safe(&render_markdown(piece));
        assert_safe(&render_markdown(&format!("Before.\n\n{piece}\n\nAfter.")));
        assert_safe(&render_markdown(&format!("text {piece} text")));
    }
}

// The fixture file mixes every adversarial kind; its output must be safe and keep the safe links.
#[test]
fn adversarial_fixture_is_safe_and_keeps_safe_links() {
    let path: PathBuf =
        [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures", "markdown", "adversarial.md"].iter().collect();
    let src = fs::read_to_string(path).unwrap();
    let out = render_markdown(&src);
    assert_safe(&out);
    assert!(out.contains("href=\"https://example.com/page\""), "{out:?}");
    assert!(out.contains("href=\"mailto:someone@example.com\""), "{out:?}");
    assert!(out.contains("rel=\"noopener noreferrer\""), "{out:?}");
}

// Escaped text stays inert text: the entity survives in the output and no tag is created.
#[test]
fn escaped_script_text_stays_text() {
    let out = render_markdown("&lt;script&gt;alert(1)&lt;/script&gt;");
    assert!(out.contains("&lt;script&gt;"), "{out:?}");
    assert!(!out.to_ascii_lowercase().contains("<script"), "{out:?}");
}

// Fullwidth brackets are text, not markup.
#[test]
fn fullwidth_brackets_are_text() {
    let out = render_markdown("\u{FF1C}script\u{FF1E}alert(1)\u{FF1C}/script\u{FF1E}");
    assert!(!out.contains("<script"), "{out:?}");
    assert_safe(&out);
}

// A plain https link keeps its href and gets the rel guard.
#[test]
fn https_link_keeps_href_and_rel() {
    let out = render_markdown("[x](https://example.com/a)");
    assert_eq!(out, "<p><a href=\"https://example.com/a\" rel=\"noopener noreferrer\">x</a></p>\n");
}

// Raw HTML is dropped before the sanitiser runs: an element the allow-list would keep (`b`, `img`) must not appear.
#[test]
fn raw_html_elements_are_dropped_even_when_allowed() {
    let out = render_markdown("<b>bold</b> and <img src=\"https://example.com/i.png\" alt=\"i\">");
    assert!(!out.contains("<b>"), "{out:?}");
    assert!(!out.contains("<img"), "{out:?}");
    assert!(out.contains("bold"), "{out:?}");
}
