//! Snippets: the part of a matching text worth showing, with the words that matched marked by byte ranges.

use std::ops::Range;

use tantivy::tokenizer::{TextAnalyzer, TokenStream};

use super::Snippet;
use super::query::MatchTerms;

/// Width of the stretch of text a snippet is built around, in bytes (about as many characters in Latin text).
const WINDOW_BYTES: usize = 160;
/// Text shown before the first highlighted word and after the last one, in bytes.
const CONTEXT_BYTES: usize = 40;

/// A matching word: where it lies in the text and which distinct query word it is.
struct Found {
    range: Range<usize>,
    word: usize,
}

/// The snippet of `text` for a query with the given words. The window is the stretch of at most
/// [`WINDOW_BYTES`] bytes with the most distinct matching words (then the most matches), widened to whole words
/// and a little context. Without a match it is the beginning of the text. Line breaks become spaces; the length
/// of the text does not change, so every range stays valid.
pub(super) fn make(text: &str, terms: &MatchTerms, analyzer: &mut TextAnalyzer) -> Snippet {
    let found = find_matches(text, terms, analyzer);
    let (from, to) = match best_window(&found) {
        Some((first, last)) => {
            let anchor = found[first].range.start..found[last].range.end;
            (
                snap_forward(text, anchor.start.saturating_sub(CONTEXT_BYTES), anchor.start),
                snap_back(text, (anchor.end + CONTEXT_BYTES).min(text.len()), anchor.end),
            )
        }
        None => (0, snap_back(text, WINDOW_BYTES.min(text.len()), 0)),
    };
    let shown: String =
        text[from..to].chars().map(|ch| if ch.is_ascii_whitespace() { ' ' } else { ch }).collect();
    let highlights = found
        .iter()
        .filter(|hit| hit.range.start >= from && hit.range.end <= to)
        .map(|hit| hit.range.start - from..hit.range.end - from)
        .collect();
    Snippet { text: shown, highlights }
}

/// Every token of `text` that is one of the query's words or begins with one of its prefixes.
fn find_matches(text: &str, terms: &MatchTerms, analyzer: &mut TextAnalyzer) -> Vec<Found> {
    let mut words: Vec<String> = Vec::new();
    let mut found = Vec::new();
    analyzer.token_stream(text).process(&mut |token| {
        let exact = terms.exact.contains(&token.text);
        if !exact && !terms.prefixes.iter().any(|prefix| token.text.starts_with(prefix.as_str())) {
            return;
        }
        let word = words.iter().position(|seen| *seen == token.text).unwrap_or_else(|| {
            words.push(token.text.clone());
            words.len() - 1
        });
        // Offsets come from the tokenizer, which cuts at character boundaries of `text`; the check keeps a
        // misbehaving tokenizer from ever producing an invalid range.
        if token.offset_to <= text.len()
            && token.offset_from < token.offset_to
            && text.is_char_boundary(token.offset_from)
            && text.is_char_boundary(token.offset_to)
        {
            found.push(Found { range: token.offset_from..token.offset_to, word });
        }
    });
    found
}

/// First and last index of the matches in the best window, or `None` without matches.
fn best_window(found: &[Found]) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize, usize)> = None; // (score, first, last)
    let mut end = 0;
    for first in 0..found.len() {
        end = end.max(first + 1);
        while end < found.len() && found[end].range.end - found[first].range.start <= WINDOW_BYTES {
            end += 1;
        }
        let mut distinct: Vec<usize> = found[first..end].iter().map(|hit| hit.word).collect();
        distinct.sort_unstable();
        distinct.dedup();
        let score = distinct.len() * 1_000_000 + (end - first);
        if best.is_none_or(|(top, _, _)| score > top) {
            best = Some((score, first, end - 1));
        }
    }
    best.map(|(_, first, last)| (first, last))
}

/// The nearest start of a word at or after `pos`, but not beyond `limit`.
fn snap_forward(text: &str, pos: usize, limit: usize) -> usize {
    let pos = text.ceil_char_boundary(pos.min(text.len()));
    if pos == 0 || pos >= limit || text[..pos].ends_with(char::is_whitespace) {
        return pos.min(limit);
    }
    match text[pos..limit].find(char::is_whitespace) {
        Some(space) => {
            let after = pos + space;
            after + text[after..].chars().next().map_or(0, char::len_utf8)
        }
        None => limit,
    }
}

/// The nearest end of a word at or before `pos`, but not before `floor`.
fn snap_back(text: &str, pos: usize, floor: usize) -> usize {
    let pos = text.floor_char_boundary(pos.min(text.len()));
    if pos >= text.len() || pos <= floor || text[pos..].starts_with(char::is_whitespace) {
        return pos.max(floor.min(text.len()));
    }
    match text[floor..pos].rfind(char::is_whitespace) {
        Some(space) => floor + space,
        None => pos,
    }
}

#[cfg(test)]
mod tests {
    use tantivy::tokenizer::{LowerCaser, SimpleTokenizer};

    use super::*;

    fn analyzer() -> TextAnalyzer {
        TextAnalyzer::builder(SimpleTokenizer::default()).filter(LowerCaser).build()
    }

    fn terms(exact: &[&str], prefixes: &[&str]) -> MatchTerms {
        MatchTerms {
            exact: exact.iter().map(|word| (*word).to_owned()).collect(),
            prefixes: prefixes.iter().map(|prefix| (*prefix).to_owned()).collect(),
        }
    }

    fn marked(snippet: &Snippet) -> Vec<&str> {
        snippet.highlights.iter().map(|range| &snippet.text[range.clone()]).collect()
    }

    #[test]
    fn short_texts_are_shown_whole_and_line_breaks_become_spaces() {
        let snippet = make("first line\nsecond Needle line", &terms(&["needle"], &[]), &mut analyzer());
        assert_eq!(snippet.text, "first line second Needle line");
        assert_eq!(marked(&snippet), ["Needle"]);
    }

    #[test]
    fn without_a_match_the_snippet_is_the_beginning_without_highlights() {
        let text = "word ".repeat(100);
        let snippet = make(&text, &terms(&["absent"], &[]), &mut analyzer());
        assert!(snippet.highlights.is_empty(), "{:?}", snippet.highlights);
        assert!(text.starts_with(snippet.text.as_str()), "{:?}", snippet.text);
        assert!(snippet.text.len() <= WINDOW_BYTES, "{}", snippet.text.len());
        let nothing = make("", &terms(&["x"], &[]), &mut analyzer());
        assert!(nothing.text.is_empty(), "{nothing:?}");
    }

    #[test]
    fn the_window_prefers_more_distinct_words_over_more_matches() {
        let filler = "filler ".repeat(60);
        let text = format!("alpha alpha alpha {filler} alpha beta {filler}");
        let snippet = make(&text, &terms(&["alpha", "beta"], &[]), &mut analyzer());
        assert_eq!(marked(&snippet), ["alpha", "beta"], "{}", snippet.text);
    }

    #[test]
    fn prefixes_mark_every_word_that_begins_with_them() {
        let snippet = make("Reading the README, ready?", &terms(&[], &["rea"]), &mut analyzer());
        assert_eq!(marked(&snippet), ["Reading", "README", "ready"]);
    }

    #[test]
    fn windows_start_and_end_between_words_and_characters() {
        let words: Vec<String> = (0..300).map(|n| format!("mötley{n}ß")).collect();
        let text = format!("{} needle {}", words[..150].join(" "), words[150..].join(" "));
        let snippet = make(&text, &terms(&["needle"], &[]), &mut analyzer());
        assert_eq!(marked(&snippet), ["needle"]);
        assert!(snippet.text.starts_with("mötley") && snippet.text.ends_with('ß'), "{:?}", snippet.text);
        assert!(text.contains(&snippet.text), "the snippet is a part of the text");
        assert!(snippet.text.len() <= 40 + WINDOW_BYTES + 40 + 12, "{}", snippet.text.len());
    }

    #[test]
    fn snapping_stays_within_its_bounds() {
        let text = "ab cd ef";
        assert_eq!(snap_forward(text, 0, 3), 0);
        assert_eq!(snap_forward(text, 1, 3), 3, "from inside a word to the next word start");
        assert_eq!(snap_forward(text, 4, 3), 3, "never beyond the limit");
        assert_eq!(snap_back(text, 4, 0), 2, "back to the end of the previous word");
        assert_eq!(snap_back(text, 5, 3), 5, "already at a word end");
        assert_eq!(snap_back(text, 100, 3), text.len());
        assert_eq!(snap_back("héllo wörld", 2, 0), 1, "inside a multi-byte character, back to its start");
    }
}
