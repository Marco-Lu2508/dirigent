//! Caret overlay and pixel layout of columns and rows. One absolutely positioned `.caret` per selection of the
//! `CursorSet` (ED5). The pure functions are tested natively; the component is compiled for wasm32.

use dirigent_editor::buffer::Buffer;
use dirigent_editor::cursor::CursorSet;
use dirigent_editor::lines::Position;
use leptos::prelude::*;

use super::viewport::LINE_HEIGHT_PX;

/// Width of one monospace cell in CSS pixels. The CSS variable `--editor-cell-width` defaults to this value.
pub const CELL_WIDTH_PX: f64 = 8.4;

/// Rounds a non-negative value down to an index. Negative and NaN values become 0; huge values saturate.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // `as` saturates and maps NaN to 0 by definition.
fn floor_index(value: f64) -> u32 {
    value.floor() as u32
}

/// Number of chars of `line` (terminator excluded), or 0 for a line that does not exist.
#[must_use]
pub fn line_len(buffer: &Buffer, line: u32) -> u32 {
    buffer.line(line).map_or(0, |t| u32::try_from(t.chars().count()).unwrap_or(u32::MAX))
}

/// Pixel offset `(left, top)` of the caret at `pos`, relative to the editor content.
#[must_use]
pub fn caret_offset(pos: Position, cell_width: f64, line_height: f64) -> (f64, f64) {
    (f64::from(pos.col) * cell_width, f64::from(pos.line) * line_height)
}

/// Pixel offsets of one caret per selection of `set`, at each selection's head.
#[must_use]
pub fn caret_offsets(set: &CursorSet, cell_width: f64, line_height: f64) -> Vec<(f64, f64)> {
    set.selections().iter().map(|s| caret_offset(s.head, cell_width, line_height)).collect()
}

/// Maps a pointer position `(x, y)`, relative to the content origin, to a buffer position. Columns and rows round
/// down; the row is clamped to the last line and the column to the line length.
#[must_use]
pub fn position_at_point(x: f64, y: f64, cell_width: f64, line_height: f64, buffer: &Buffer) -> Position {
    let last = buffer.len_lines().saturating_sub(1);
    let line = floor_index(y / line_height).min(last);
    let col = floor_index(x / cell_width).min(line_len(buffer, line));
    Position { line, col }
}

/// Carets of `set`, one `.caret` element per selection.
#[component]
pub fn Carets(#[prop(into)] set: Signal<CursorSet>) -> impl IntoView {
    move || {
        set.with(|s| caret_offsets(s, CELL_WIDTH_PX, LINE_HEIGHT_PX))
            .into_iter()
            .map(|(left, top)| {
                view! {
                    <div
                        class="caret"
                        aria-hidden="true"
                        style=format!(
                            "position:absolute;pointer-events:none;background:currentColor;width:1px;left:{left}px;top:{top}px;height:{LINE_HEIGHT_PX}px"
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

    fn buf(text: &str) -> Buffer {
        Buffer::from_text(text)
    }

    fn at(line: u32, col: u32) -> Position {
        Position { line, col }
    }

    #[test]
    fn caret_at_1_1_sits_one_cell_right_and_one_row_down() {
        // Acceptance test 1 (native form): left = 1 * cell width, top = 1 * line height.
        let (left, top) = caret_offset(at(1, 1), CELL_WIDTH_PX, LINE_HEIGHT_PX);
        assert_eq!(left, 1.0 * CELL_WIDTH_PX);
        assert_eq!(top, 1.0 * LINE_HEIGHT_PX);
    }

    #[test]
    fn two_selections_give_two_carets() {
        // Acceptance test 2 (native form).
        let set = CursorSet::from_selections(vec![
            dirigent_editor::cursor::Selection::caret(at(0, 0)),
            dirigent_editor::cursor::Selection::caret(at(1, 1)),
        ]);
        assert_eq!(caret_offsets(&set, CELL_WIDTH_PX, LINE_HEIGHT_PX).len(), 2);
    }

    #[test]
    fn click_at_2_5_cells_gives_column_2() {
        // Acceptance test 5: rounding down. Uses the same float arithmetic as the DOM test.
        let x = 2.5 * CELL_WIDTH_PX;
        assert_eq!(position_at_point(x, 0.0, CELL_WIDTH_PX, LINE_HEIGHT_PX, &buf("abcdef")), at(0, 2));
    }

    #[test]
    fn click_rows_round_down_and_clamp_to_the_last_line() {
        let b = buf("ab\ncd");
        assert_eq!(position_at_point(0.0, LINE_HEIGHT_PX * 1.9, CELL_WIDTH_PX, LINE_HEIGHT_PX, &b), at(1, 0));
        assert_eq!(position_at_point(0.0, 10_000.0, CELL_WIDTH_PX, LINE_HEIGHT_PX, &b), at(1, 0));
        assert_eq!(position_at_point(0.0, -5.0, CELL_WIDTH_PX, LINE_HEIGHT_PX, &b), at(0, 0));
    }

    #[test]
    fn click_past_the_line_end_clamps_to_the_line_length() {
        let b = buf("ab\ncd");
        assert_eq!(position_at_point(500.0, 0.0, CELL_WIDTH_PX, LINE_HEIGHT_PX, &b), at(0, 2));
        assert_eq!(position_at_point(f64::NAN, f64::NAN, CELL_WIDTH_PX, LINE_HEIGHT_PX, &b), at(0, 0));
    }

    #[test]
    fn line_len_counts_chars_and_is_zero_past_the_end() {
        let b = buf("a😀\nxy");
        assert_eq!(line_len(&b, 0), 2);
        assert_eq!(line_len(&b, 9), 0);
    }
}
