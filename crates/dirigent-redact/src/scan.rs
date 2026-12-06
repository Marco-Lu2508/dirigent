//! Span handling: exact-value search, merging of overlapping spans and output assembly.
//!
//! Every search here is linear in the input. Overlapping spans from different patterns are
//! merged into one replacement, so no secret byte is left visible in the output.

use std::borrow::Cow;

use crate::REDACTED;

/// A byte range of the input to replace with `with`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Span {
    /// First byte of the range.
    pub(crate) start: usize,
    /// One past the last byte of the range.
    pub(crate) end: usize,
    /// Replacement text.
    pub(crate) with: &'static str,
}

/// Spans where each exact secret occurs in `input`.
pub(crate) fn exact_spans(input: &str, secrets: &[String]) -> Vec<Span> {
    secrets
        .iter()
        .flat_map(|secret| {
            input.match_indices(secret.as_str()).map(|(start, found)| Span {
                start,
                end: start + found.len(),
                with: REDACTED,
            })
        })
        .collect()
}

/// Assembles the output: every span becomes its replacement. Spans that overlap an earlier span
/// extend its coverage and add no text. Returns `Borrowed` when there are no spans.
pub(crate) fn apply(input: &str, mut spans: Vec<Span>) -> Cow<'_, str> {
    if spans.is_empty() {
        return Cow::Borrowed(input);
    }
    spans.sort_unstable_by(|a, b| a.start.cmp(&b.start).then(b.end.cmp(&a.end)));
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;
    for span in spans {
        if span.start >= cursor {
            out.push_str(&input[cursor..span.start]);
            out.push_str(span.with);
            cursor = span.end;
        } else if span.end > cursor {
            cursor = span.end;
        }
    }
    out.push_str(&input[cursor..]);
    Cow::Owned(out)
}
