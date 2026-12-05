//! Row layout of a file diff in inline and split mode, with a windowed view for large diffs.

use dirigent_types::{DiffViewMode, FileDiff, Hunk, LineKind, Span};

use crate::pairs::{cell, line_spans, run_end, split_pairs, to_u32};

/// `line` value of an [`InlineRow`] (and `left` of a [`SplitRow`]) that marks a hunk header row.
const HEADER: u32 = u32::MAX;

/// Index row of inline mode. `line` indexes `hunk.lines` of the hunk at position `hunk` in `file.hunks`;
/// `line == u32::MAX` marks the hunk header row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InlineRow {
    /// Position of the hunk in `file.hunks`.
    pub hunk: u32,
    /// Index into `hunk.lines`, or `u32::MAX` for the header.
    pub line: u32,
}

/// Index row of split mode. `left` and `right` index `hunk.lines`; `None` is an empty cell. A header row has
/// `left == Some(u32::MAX)` and `right == None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitRow {
    /// Position of the hunk in `file.hunks`.
    pub hunk: u32,
    /// Index of the left (old side) line, or `Some(u32::MAX)` for the header.
    pub left: Option<u32>,
    /// Index of the right (new side) line.
    pub right: Option<u32>,
}

/// One cell of a split row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// Role of the line in this cell.
    pub kind: LineKind,
    /// 1-based line number on the side of this cell (0 when the source line has none).
    pub no: u32,
    /// Line text without its newline.
    pub text: String,
    /// Changed byte ranges inside `text`, empty unless word diff applies.
    pub spans: Vec<Span>,
}

/// One rendered row of a diff view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowView {
    /// Hunk header, `@@ -a,b +c,d @@ heading`.
    HunkHeader {
        /// Header text.
        text: String,
    },
    /// Inline line row.
    Inline {
        /// Role of the line.
        kind: LineKind,
        /// Old-side line number, when the line has one.
        old_no: Option<u32>,
        /// New-side line number, when the line has one.
        new_no: Option<u32>,
        /// Line text without its newline.
        text: String,
        /// Changed byte ranges inside `text`.
        spans: Vec<Span>,
    },
    /// Split row: left is the old side, right the new side.
    Split {
        /// Left cell, `None` when empty.
        left: Option<Cell>,
        /// Right cell, `None` when empty.
        right: Option<Cell>,
    },
}

/// Split rows of a hunk as pairs of indexes into `hunk.lines`. Context lines pair with themselves. A run of
/// removed lines and the run of added lines after it pair by position (removed run i with added run i);
/// leftovers pair with `None`.
#[must_use]
pub fn paired(hunk: &Hunk) -> Vec<(Option<u32>, Option<u32>)> {
    split_pairs(hunk, 0, usize::MAX).into_iter().map(|(l, r)| (l.map(to_u32), r.map(to_u32))).collect()
}

/// Number of split rows of a hunk without building them; same walk as [`paired`].
fn pair_count(hunk: &Hunk) -> usize {
    let lines = &hunk.lines;
    let mut count = 0;
    let mut i = 0;
    while let Some(line) = lines.get(i) {
        if line.kind == LineKind::Context {
            count += 1;
            i += 1;
            continue;
        }
        let removed_end = run_end(lines, i, LineKind::Removed);
        let added_end = run_end(lines, removed_end, LineKind::Added);
        count += (removed_end - i).max(added_end - removed_end);
        i = added_end;
    }
    count
}

/// Number of rows a hunk takes in `mode` (its header plus its rows).
fn hunk_row_count(hunk: &Hunk, mode: DiffViewMode) -> usize {
    1 + match mode {
        DiffViewMode::Inline => hunk.lines.len(),
        DiffViewMode::Split => pair_count(hunk),
    }
}

/// Number of rows [`window_rows`] would produce for the whole file.
///
/// Inline counts are O(hunks). Split counts walk the lines of each hunk without allocating.
#[must_use]
pub fn row_count(file: &FileDiff, mode: DiffViewMode) -> usize {
    file.hunks.iter().map(|hunk| hunk_row_count(hunk, mode)).sum()
}

/// Inline index rows of the whole file: one header per hunk, then one row per line.
#[must_use]
pub fn inline_rows(file: &FileDiff) -> Vec<InlineRow> {
    let mut rows = Vec::new();
    for (hi, hunk) in file.hunks.iter().enumerate() {
        let hunk_index = to_u32(hi);
        rows.push(InlineRow { hunk: hunk_index, line: HEADER });
        for li in 0..hunk.lines.len() {
            rows.push(InlineRow { hunk: hunk_index, line: to_u32(li) });
        }
    }
    rows
}

/// Split index rows of the whole file: one header per hunk, then the pairs of [`paired`].
#[must_use]
pub fn split_rows(file: &FileDiff) -> Vec<SplitRow> {
    let mut rows = Vec::new();
    for (hi, hunk) in file.hunks.iter().enumerate() {
        let hunk_index = to_u32(hi);
        rows.push(SplitRow { hunk: hunk_index, left: Some(HEADER), right: None });
        for (left, right) in paired(hunk) {
            rows.push(SplitRow { hunk: hunk_index, left, right });
        }
    }
    rows
}

/// `@@ -a,b +c,d @@ heading` for a hunk.
fn header_text(hunk: &Hunk) -> String {
    let mut text =
        format!("@@ -{},{} +{},{} @@", hunk.old_start, hunk.old_lines, hunk.new_start, hunk.new_lines);
    if !hunk.heading.is_empty() {
        text.push(' ');
        text.push_str(&hunk.heading);
    }
    text
}

/// Rows `[first, first + count)` of the view of `file` in `mode`, with word spans when `word_diff`.
///
/// Every hunk contributes a header row followed by its body rows. Only the requested rows are built, so the
/// result never holds more than `count` rows, and `first` past the end gives an empty vector.
#[must_use]
pub fn window_rows(
    file: &FileDiff,
    mode: DiffViewMode,
    first: usize,
    count: usize,
    word_diff: bool,
) -> Vec<RowView> {
    let mut out = Vec::new();
    if count == 0 {
        return out;
    }
    let end = first.saturating_add(count);
    let mut base = 0usize;
    for hunk in &file.hunks {
        let n = hunk_row_count(hunk, mode);
        if base + n <= first {
            base += n;
            continue;
        }
        if base >= end {
            break;
        }
        // Rows of this hunk in view: relative indexes [lo, hi); 0 is the header.
        let lo = first.saturating_sub(base);
        let hi = (end - base).min(n);
        if lo == 0 {
            out.push(RowView::HunkHeader { text: header_text(hunk) });
        }
        let body_start = lo.max(1) - 1;
        let body_end = hi.saturating_sub(1);
        if body_end > body_start {
            match mode {
                DiffViewMode::Inline => {
                    for li in body_start..body_end {
                        let line = &hunk.lines[li];
                        out.push(RowView::Inline {
                            kind: line.kind,
                            old_no: line.old_no,
                            new_no: line.new_no,
                            text: line.text.clone(),
                            spans: line_spans(&hunk.lines, li, word_diff),
                        });
                    }
                }
                DiffViewMode::Split => {
                    for (l, r) in split_pairs(hunk, body_start, body_end - body_start) {
                        out.push(RowView::Split {
                            left: l.map(|i| cell(&hunk.lines, i, true, word_diff)),
                            right: r.map(|i| cell(&hunk.lines, i, false, word_diff)),
                        });
                    }
                }
            }
        }
        base += n;
    }
    out
}
