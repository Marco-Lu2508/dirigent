//! Word-level spans inside a changed line, for intra-line highlighting.

use dirigent_types::Span;
use similar::{Algorithm, DiffTag, capture_diff_slices};

/// Lines longer than this (in bytes, either side) get no word spans; the diff would cost more than it shows.
pub const WORD_DIFF_MAX_BYTES: usize = 2000;

/// Word spans of a removed line (`old`) and an added line (`new`).
///
/// Returns the byte ranges that differ in `old` (deleted tokens) and in `new` (inserted tokens). Adjacent
/// ranges are merged. Returns `([], [])` when the lines are equal or when either one is longer than
/// [`WORD_DIFF_MAX_BYTES`]. Every offset lies on a char boundary because tokens are whole substrings.
#[must_use]
pub fn word_spans(old: &str, new: &str) -> (Vec<Span>, Vec<Span>) {
    if old == new || old.len() > WORD_DIFF_MAX_BYTES || new.len() > WORD_DIFF_MAX_BYTES {
        return (Vec::new(), Vec::new());
    }
    let old_tokens = tokenize(old);
    let new_tokens = tokenize(new);
    let mut old_spans = Vec::new();
    let mut new_spans = Vec::new();
    for op in capture_diff_slices(Algorithm::Myers, &old_tokens, &new_tokens) {
        let (tag, old_range, new_range) = op.as_tag_tuple();
        if matches!(tag, DiffTag::Delete | DiffTag::Replace) {
            push_span(&mut old_spans, &old_tokens, old_range.start, old_range.end);
        }
        if matches!(tag, DiffTag::Insert | DiffTag::Replace) {
            push_span(&mut new_spans, &new_tokens, new_range.start, new_range.end);
        }
    }
    (old_spans, new_spans)
}

/// Splits `text` into tokens: runs of word characters (alphanumeric or `_`), runs of whitespace, and every
/// other character on its own. Concatenating the tokens gives `text` back, so byte offsets add up.
fn tokenize(text: &str) -> Vec<&str> {
    #[derive(PartialEq, Clone, Copy)]
    enum Class {
        Word,
        Space,
        Other,
    }
    let class_of = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            Class::Word
        } else if c.is_whitespace() {
            Class::Space
        } else {
            Class::Other
        }
    };
    let mut tokens = Vec::new();
    let mut start = 0usize;
    let mut prev: Option<Class> = None;
    for (i, c) in text.char_indices() {
        let class = class_of(c);
        if prev.is_some_and(|p| p != class || class == Class::Other) {
            tokens.push(&text[start..i]);
            start = i;
        }
        prev = Some(class);
    }
    if start < text.len() {
        tokens.push(&text[start..]);
    }
    tokens
}

/// Appends the byte range of tokens `[from, to)` of `tokens`, merging it into the previous span when they
/// touch. Empty token ranges add nothing.
fn push_span(spans: &mut Vec<Span>, tokens: &[&str], from: usize, to: usize) {
    if from >= to {
        return;
    }
    let start: usize = tokens[..from].iter().map(|t| t.len()).sum();
    let end: usize = start + tokens[from..to].iter().map(|t| t.len()).sum::<usize>();
    // Lines are capped at WORD_DIFF_MAX_BYTES, so offsets fit in u32; saturating keeps this total anyway.
    let start = u32::try_from(start).unwrap_or(u32::MAX);
    let end = u32::try_from(end).unwrap_or(u32::MAX);
    if let Some(last) = spans.last_mut().filter(|last| last.end == start) {
        last.end = end;
        return;
    }
    spans.push(Span { start, end });
}
