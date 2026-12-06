//! Markdown preview. The HTML comes from `FILES_MARKDOWN`, which the server has already sanitised (ED10, `ammonia`).
//! This module adds a client-side belt-and-braces check and the link attributes; it never adds raw HTML of its own.

use leptos::prelude::*;

/// Result of checking the sanitised HTML before it is placed in the DOM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkdownOutcome {
    /// The HTML passed the check; anchors already carry `target` and `rel`.
    Html(String),
    /// The HTML still contains something the sanitiser must have removed. The UI shows the download link only.
    Rejected,
}

/// `true` when `lower` (already lower-cased) contains a handler attribute such as ` onclick=`. Scans for whitespace,
/// then `on`, then one or more letters, then `=`.
fn has_handler_attribute(lower: &str) -> bool {
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i + 3 < bytes.len() {
        if bytes[i].is_ascii_whitespace() && &bytes[i + 1..i + 3] == b"on" {
            let mut j = i + 3;
            while j < bytes.len() && bytes[j].is_ascii_lowercase() {
                j += 1;
            }
            if j > i + 3 && j < bytes.len() && bytes[j] == b'=' {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Checks the sanitised HTML with simple string rules. Rejects `<script`, handler attributes and `javascript:` after
/// lower-casing. Passing the check does not make the HTML safe by itself: the server's sanitiser is the real guard.
#[must_use]
pub fn check(html: &str) -> MarkdownOutcome {
    let lower = html.to_ascii_lowercase();
    if lower.contains("<script") || lower.contains("javascript:") || has_handler_attribute(&lower) {
        return MarkdownOutcome::Rejected;
    }
    MarkdownOutcome::Html(add_link_attributes(html))
}

/// Adds `target="_blank"` and `rel="noopener noreferrer"` to every `<a ` start tag, by string rewrite. Case of the
/// tag is ignored. Anchors without attributes (`<a>`) are left alone; they have no `href` to open.
#[must_use]
pub fn add_link_attributes(html: &str) -> String {
    let mut out = String::with_capacity(html.len() + 64);
    let mut rest = html;
    while let Some(pos) = find_anchor_start(rest) {
        out.push_str(&rest[..pos]);
        out.push_str("<a target=\"_blank\" rel=\"noopener noreferrer\" ");
        rest = &rest[pos + 3..];
    }
    out.push_str(rest);
    out
}

/// Byte index of the next `<a ` (any case) in `text`, or `None`.
fn find_anchor_start(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    (0..bytes.len().saturating_sub(2))
        .find(|&i| bytes[i] == b'<' && bytes[i + 1].eq_ignore_ascii_case(&b'a') && bytes[i + 2] == b' ')
}

/// Places the checked Markdown HTML. This is the only `inner_html` of the files browser: the HTML has been sanitised
/// by the server (`dirigent_files` Markdown sanitising, ED10) and passed [`check`]. Nothing else is ever inserted raw.
// Leptos component props are owned by the macro, so `html` is taken by value; it is only borrowed here.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn MarkdownView(#[prop(into)] html: String, #[prop(into)] download: String) -> impl IntoView {
    match check(&html) {
        MarkdownOutcome::Html(safe) => view! {
            <div class="files-markdown" inner_html=safe></div>
        }
        .into_any(),
        MarkdownOutcome::Rejected => view! {
            <p class="files-note">"The preview was refused by the browser check. Download the file instead."</p>
            <a class="files-download" href=download download="">"Download"</a>
        }
        .into_any(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Acceptance test 4: a script tag in the response is rejected by the client check, so the UI shows the
    /// download link and never places the HTML in the DOM.
    #[test]
    fn script_tag_in_the_response_is_rejected() {
        assert_eq!(check("<p>hi</p><script>alert(1)</script>"), MarkdownOutcome::Rejected);
        assert_eq!(check("<P>x</P><SCRIPT src=x></SCRIPT>"), MarkdownOutcome::Rejected);
    }

    #[test]
    fn handler_attributes_and_javascript_urls_are_rejected() {
        assert_eq!(check("<img src=x onerror=alert(1)>"), MarkdownOutcome::Rejected);
        assert_eq!(check("<p onclick=\"x()\">a</p>"), MarkdownOutcome::Rejected);
        assert_eq!(check("<a href=\"JavaScript:alert(1)\">x</a>"), MarkdownOutcome::Rejected);
    }

    #[test]
    fn plain_sanitised_html_passes_and_gets_link_attributes() {
        let html = "<h1>Title</h1><p>text on the page</p><a href=\"https://example.org\">link</a>";
        match check(html) {
            MarkdownOutcome::Html(out) => {
                assert!(out.contains(
                    "<a target=\"_blank\" rel=\"noopener noreferrer\" href=\"https://example.org\">"
                ));
                assert!(out.contains("<p>text on the page</p>"));
                assert!(!out.to_ascii_lowercase().contains("<script"));
            }
            MarkdownOutcome::Rejected => panic!("sanitised html must pass"),
        }
    }

    #[test]
    fn anchor_rewrite_ignores_case_and_leaves_other_tags() {
        let out = add_link_attributes("<A href=\"#x\">a</A><abbr>b</abbr><a>c</a>");
        assert_eq!(out.matches("target=\"_blank\"").count(), 1);
        assert!(out.contains("<abbr>b</abbr>"));
        assert!(out.contains("<a>c</a>"));
    }
}
