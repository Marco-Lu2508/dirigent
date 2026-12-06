//! Selection overlay: one `.sel` element per row segment of each non-caret selection. Pure functions are tested
//! natively; the component is compiled for wasm32.

use std::ops::Range;

use dirigent_editor::buffer::Buffer;
use dirigent_editor::cursor::{CursorSet, Selection};
use leptos::prelude::*;

use super::cursors::{CELL_WIDTH_PX, line_len};
use super::viewport::LINE_HEIGHT_PX;

/// The part of one selection that lies on one row: columns `start_col..end_col` of `line`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    /// Row index.
    pub line: u32,
    /// First covered column.
    pub start_col: u32,
    /// Column after the last covered char.
    pub end_col: u32,
}

/// Row segments of `sel`. The first row runs from the start column to the row end, middle rows are full, the last
/// row runs from column 0 to the end column. A single-row selection gives one segment; a caret gives none.
#[must_use]
pub fn selection_segments(sel: Selection, buffer: &Buffer) -> Vec<Segment> {
    if sel.is_caret() {
        return Vec::new();
    }
    let (start, end) = (sel.start(), sel.end());
    (start.line..=end.line)
        .map(|line| Segment {
            line,
            start_col: if line == start.line { start.col } else { 0 },
            end_col: if line == end.line { end.col } else { line_len(buffer, line) },
        })
        .collect()
}

/// Selection rectangles of every non-caret selection, for the rows of `visible` only.
#[component]
pub fn Selections(
    #[prop(into)] set: Signal<CursorSet>,
    buffer: RwSignal<Buffer>,
    #[prop(into)] range: Signal<Range<u32>>,
) -> impl IntoView {
    move || {
        let visible = range.get();
        let segments: Vec<Segment> = set.with(|s| {
            buffer.with(|b| {
                s.selections().iter().flat_map(|sel| selection_segments(*sel, b)).collect::<Vec<_>>()
            })
        });
        segments
            .into_iter()
            .filter(|seg| visible.contains(&seg.line))
            .map(|seg| {
                let left = f64::from(seg.start_col) * CELL_WIDTH_PX;
                let width = f64::from(seg.end_col.saturating_sub(seg.start_col)) * CELL_WIDTH_PX;
                let top = f64::from(seg.line) * LINE_HEIGHT_PX;
                view! {
                    <div
                        class="sel"
                        aria-hidden="true"
                        style=format!(
                            "position:absolute;pointer-events:none;left:{left}px;width:{width}px;top:{top}px;height:{LINE_HEIGHT_PX}px"
                        )
                    ></div>
                }
            })
            .collect_view()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dirigent_editor::lines::Position;

    fn at(line: u32, col: u32) -> Position {
        Position { line, col }
    }

    fn sel(a: Position, h: Position) -> Selection {
        Selection { anchor: a, head: h }
    }

    #[test]
    fn two_row_selection_splits_into_two_segments() {
        // Acceptance test 3: (0,1)-(1,1) in "ab\ncd": row 0 from column 1 to the end, row 1 from 0 to 1.
        let b = Buffer::from_text("ab\ncd");
        let segs = selection_segments(sel(at(0, 1), at(1, 1)), &b);
        assert_eq!(
            segs,
            vec![
                Segment { line: 0, start_col: 1, end_col: 2 },
                Segment { line: 1, start_col: 0, end_col: 1 }
            ]
        );
    }

    #[test]
    fn middle_rows_are_full_rows() {
        let b = Buffer::from_text("abc\nde\nfghi");
        let segs = selection_segments(sel(at(0, 1), at(2, 2)), &b);
        assert_eq!(segs.len(), 3);
        assert_eq!(segs[1], Segment { line: 1, start_col: 0, end_col: 2 });
        assert_eq!(segs[2], Segment { line: 2, start_col: 0, end_col: 2 });
    }

    #[test]
    fn single_row_selection_is_one_segment() {
        let b = Buffer::from_text("abcdef");
        assert_eq!(
            selection_segments(sel(at(0, 4), at(0, 1)), &b),
            vec![Segment { line: 0, start_col: 1, end_col: 4 }]
        );
    }

    #[test]
    fn caret_gives_no_segment() {
        let b = Buffer::from_text("abc");
        assert_eq!(selection_segments(Selection::caret(at(0, 1)), &b), vec![]);
    }

    #[test]
    fn segments_count_chars_not_bytes() {
        // "é" is two bytes and one char; the row end is column 2.
        let b = Buffer::from_text("é😀\nx");
        let segs = selection_segments(sel(at(0, 1), at(1, 0)), &b);
        assert_eq!(segs[0], Segment { line: 0, start_col: 1, end_col: 2 });
    }
}
