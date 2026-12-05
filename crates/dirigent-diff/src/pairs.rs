//! Pairing and cell helpers of the row layout: which removed and added lines face each other, and the
//! split cells built from them. Private to the crate; `layout` is the public face.

use dirigent_types::{DiffLine, Hunk, LineKind, Span};

use crate::layout::Cell;
use crate::words::word_spans;

/// Converts an index to `u32`, saturating (lines and hunks are capped far below `u32::MAX`).
pub(crate) fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// End (exclusive) of the run of lines of `kind` that starts at `start`.
pub(crate) fn run_end(lines: &[DiffLine], start: usize, kind: LineKind) -> usize {
    let mut end = start;
    while lines.get(end).is_some_and(|line| line.kind == kind) {
        end += 1;
    }
    end
}

/// Index of the line that pairs with line `i`: the added partner of a removed line and the reverse. `None`
/// for context lines and for lines without a partner.
pub(crate) fn partner(lines: &[DiffLine], i: usize) -> Option<usize> {
    match lines.get(i)?.kind {
        LineKind::Context => None,
        LineKind::Removed => {
            let mut start = i;
            while start > 0 && lines[start - 1].kind == LineKind::Removed {
                start -= 1;
            }
            let removed_end = run_end(lines, start, LineKind::Removed);
            let added_end = run_end(lines, removed_end, LineKind::Added);
            let p = removed_end + (i - start);
            (p < added_end).then_some(p)
        }
        LineKind::Added => {
            let mut added_start = i;
            while added_start > 0 && lines[added_start - 1].kind == LineKind::Added {
                added_start -= 1;
            }
            let mut start = added_start;
            while start > 0 && lines[start - 1].kind == LineKind::Removed {
                start -= 1;
            }
            let p = start + (i - added_start);
            (p < added_start).then_some(p)
        }
    }
}

/// Word spans of line `i`, computed against its partner; empty unless `word_diff` and a partner exists.
pub(crate) fn line_spans(lines: &[DiffLine], i: usize, word_diff: bool) -> Vec<Span> {
    if !word_diff {
        return Vec::new();
    }
    let Some(p) = partner(lines, i) else {
        return Vec::new();
    };
    let removed = lines[i].kind == LineKind::Removed;
    let (old, new) = if removed { (i, p) } else { (p, i) };
    let (old_spans, new_spans) = word_spans(&lines[old].text, &lines[new].text);
    if removed { old_spans } else { new_spans }
}

/// Split cell of line `i`. `left` selects the old-side line number.
pub(crate) fn cell(lines: &[DiffLine], i: usize, left: bool, word_diff: bool) -> Cell {
    let line = &lines[i];
    let no = if left { line.old_no } else { line.new_no };
    Cell {
        kind: line.kind,
        no: no.unwrap_or(0),
        text: line.text.clone(),
        spans: line_spans(lines, i, word_diff),
    }
}

/// Split pairs of a hunk with index in `[skip, skip + take)`, without building the others.
pub(crate) fn split_pairs(hunk: &Hunk, skip: usize, take: usize) -> Vec<(Option<usize>, Option<usize>)> {
    let lines = &hunk.lines;
    let end = skip.saturating_add(take);
    let mut out = Vec::new();
    let mut idx = 0usize;
    let mut i = 0usize;
    while i < lines.len() && idx < end {
        if lines[i].kind == LineKind::Context {
            if idx >= skip {
                out.push((Some(i), Some(i)));
            }
            idx += 1;
            i += 1;
            continue;
        }
        let re = run_end(lines, i, LineKind::Removed);
        let ae = run_end(lines, re, LineKind::Added);
        for j in 0..(re - i).max(ae - re) {
            if idx >= end {
                break;
            }
            if idx >= skip {
                let left = (i + j < re).then_some(i + j);
                let right = (re + j < ae).then_some(re + j);
                out.push((left, right));
            }
            idx += 1;
        }
        i = ae;
    }
    out
}
