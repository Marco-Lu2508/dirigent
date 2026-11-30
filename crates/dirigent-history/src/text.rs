//! Small text helpers shared by sources: titles, truncation and stripping of injected tag blocks.

/// Longest title kept, in characters.
pub const TITLE_MAX_CHARS: usize = 100;

/// Longest tool output a source keeps per call, in characters; a `cat` of a large file is not conversation.
pub const TOOL_OUTPUT_MAX_CHARS: usize = 64 * 1024;

/// `text` cut to at most `max_chars` characters (not bytes); a cut is marked with `…`, which counts.
#[must_use]
pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// A title from free text: the first non-blank line with Markdown links folded to their labels and runs of
/// white space collapsed, cut to [`TITLE_MAX_CHARS`]. `None` when nothing is left.
#[must_use]
pub fn title_from_text(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    let folded = fold_markdown_links(line);
    let collapsed = folded.split_whitespace().collect::<Vec<_>>().join(" ");
    (!collapsed.is_empty()).then(|| truncate_chars(&collapsed, TITLE_MAX_CHARS))
}

/// `[label](target)` becomes `label`; anything that is not a complete link stays as written.
#[must_use]
pub fn fold_markdown_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let after_open = &rest[open + 1..];
        let link = after_open.find("](").and_then(|close| {
            let target = &after_open[close + 2..];
            target.find(')').map(|end| (close, close + 2 + end + 1))
        });
        match link {
            Some((label_end, consumed)) if !after_open[..label_end].contains('[') => {
                out.push_str(&rest[..open]);
                out.push_str(&after_open[..label_end]);
                rest = &after_open[consumed..];
            }
            _ => {
                out.push_str(&rest[..=open]);
                rest = after_open;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Removes every `<tag>…</tag>` block for the given tag names. Blocks do not nest; an opening tag without a
/// closing one is kept, so text the user typed is never swallowed by a stray `<tag>`.
#[must_use]
pub fn strip_tag_blocks(text: &str, tags: &[&str]) -> String {
    let mut out = text.to_owned();
    for tag in tags {
        let open = format!("<{tag}>");
        let close = format!("</{tag}>");
        let mut search_from = 0;
        while let Some(start) = out[search_from..].find(&open).map(|at| at + search_from) {
            match out[start + open.len()..].find(&close) {
                Some(end) => {
                    let block_end = start + open.len() + end + close.len();
                    out.replace_range(start..block_end, "");
                    search_from = start;
                }
                None => break,
            }
        }
    }
    out
}

/// The trimmed text inside the first `<tag>…</tag>` block, or `None` when there is none or it is blank.
#[must_use]
pub fn tag_content<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&close)? + start;
    let inner = text[start..end].trim();
    (!inner.is_empty()).then_some(inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncation_counts_characters_not_bytes() {
        assert_eq!(truncate_chars("äöü", 3), "äöü");
        assert_eq!(truncate_chars("äöüß", 3), "äö…");
        assert_eq!(truncate_chars("", 0), "");
    }

    #[test]
    fn titles_take_the_first_line_and_fold_links() {
        assert_eq!(
            title_from_text("\n  fix [main.rs](file:///a/main.rs)  now\nsecond"),
            Some("fix main.rs now".into())
        );
        assert_eq!(title_from_text(" \n\t"), None);
        assert_eq!(title_from_text(&"x".repeat(150)).unwrap().chars().count(), TITLE_MAX_CHARS);
        assert_eq!(fold_markdown_links("a [b] (c) [d](e"), "a [b] (c) [d](e");
    }

    #[test]
    fn tag_blocks_are_removed_but_unclosed_tags_stay() {
        let text = "<system-reminder>x</system-reminder>hello <a>1</a><a>2</a> <b>open";
        assert_eq!(strip_tag_blocks(text, &["system-reminder", "a", "b"]), "hello  <b>open");
        assert_eq!(tag_content("<command-name> /init </command-name>", "command-name"), Some("/init"));
        assert_eq!(tag_content("<x></x>", "x"), None);
    }
}
