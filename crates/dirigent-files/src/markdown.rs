//! Markdown to sanitised HTML for previews (P2 ED10, decision D6 and security rule 1).
//!
//! Raw HTML in the source is dropped, never passed through. The HTML that pulldown-cmark produces then passes an
//! `ammonia` allow-list: no `script`, `style`, `iframe`, `object`, `embed`, `form` or `input`; no event attributes;
//! links and images keep only `http`, `https`, `mailto` and relative URLs.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use ammonia::{Builder, UrlRelative};
use pulldown_cmark::{CowStr, Event, Options, Parser, html};

/// Largest Markdown source that is rendered. Longer sources are cut at this byte offset (on a character boundary).
pub const MAX_SOURCE_BYTES: usize = 2 * 1024 * 1024;

/// Paragraph appended after a truncated source, so the reader sees that the preview is incomplete.
const TRUNCATED_NOTE: &str = "\n\n(preview truncated)\n";

/// Tags removed from the default `ammonia` allow-list. `script` and `style` are also clean-content tags there.
const REMOVED_TAGS: &[&str] = &["embed", "form", "iframe", "input", "object", "script", "style"];

/// URL schemes allowed in `href` and `src`. Relative URLs are always allowed.
const URL_SCHEMES: &[&str] = &["http", "https", "mailto"];

/// Renders Markdown to an HTML string that is safe to insert into the page.
///
/// Guarantees: the output has no `script`, `style`, `iframe`, `object`, `embed`, `form` or `input` element and no
/// event-handler attribute; no `href` or `src` uses a scheme other than `http`, `https` or `mailto`, and relative
/// URLs are kept; every link carries `rel="noopener noreferrer"`; a source longer than [`MAX_SOURCE_BYTES`] is cut
/// and ends with a `(preview truncated)` paragraph.
#[must_use]
pub fn render_markdown(src: &str) -> String {
    let source = truncate_source(src);
    let mut raw = String::new();
    html::push_html(&mut raw, Parser::new_ext(&source, options()).filter_map(map_event));
    sanitiser().clean(&raw).to_string()
}

/// Parser options: tables, strikethrough, task lists and footnotes. Raw HTML has no option; it is dropped in [`map_event`].
fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
}

/// Drops raw HTML events and turns task-list markers into text, because the allow-list removes `input`.
fn map_event(event: Event<'_>) -> Option<Event<'_>> {
    match event {
        Event::Html(_) | Event::InlineHtml(_) => None,
        Event::TaskListMarker(done) => {
            let marker = if done { "[x] " } else { "[ ] " };
            Some(Event::Text(CowStr::Borrowed(marker)))
        }
        other => Some(other),
    }
}

/// Cuts the source at [`MAX_SOURCE_BYTES`] and appends the truncation note. Shorter sources are borrowed unchanged.
fn truncate_source(src: &str) -> Cow<'_, str> {
    if src.len() <= MAX_SOURCE_BYTES {
        return Cow::Borrowed(src);
    }
    let mut end = MAX_SOURCE_BYTES;
    while !src.is_char_boundary(end) {
        end -= 1;
    }
    Cow::Owned(format!("{}{}", &src[..end], TRUNCATED_NOTE))
}

/// The allow-list: the `ammonia` default tags minus [`REMOVED_TAGS`], attributes only on `a` and `img` beyond the
/// defaults, and [`URL_SCHEMES`] for URL attributes.
fn sanitiser() -> Builder<'static> {
    let mut builder = Builder::default();
    builder
        .rm_tags(REMOVED_TAGS)
        .generic_attributes(HashSet::new())
        .url_schemes(URL_SCHEMES.iter().copied().collect())
        .url_relative(UrlRelative::PassThrough)
        .link_rel(Some("noopener noreferrer"));

    let mut attributes: HashMap<&'static str, HashSet<&'static str>> = builder.clone_tag_attributes();
    attributes.insert("a", ["href", "title"].into_iter().collect());
    attributes.insert("img", ["alt", "height", "src", "title", "width"].into_iter().collect());
    builder.tag_attributes(attributes);
    builder
}
