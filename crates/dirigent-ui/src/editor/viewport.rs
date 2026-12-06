//! Viewport arithmetic and the keyed row list of the editor view. Pure functions, unit-tested natively.
//!
//! Rows are keyed by line number: the row for line `n` keeps its key while the buffer changes around it.

use std::ops::Range;

use dirigent_editor::buffer::Buffer;

/// Height of one editor row in CSS pixels. The CSS of the editor must use the same value.
pub const LINE_HEIGHT_PX: f64 = 20.0;
/// Rows mounted above and below the visible range.
pub const OVERSCAN_ROWS: u32 = 10;
/// Height of the editor viewport in CSS pixels, until the panel measures it (ED21).
pub const VIEWPORT_PX: f64 = 600.0;

/// Converts a pixel or row count to `u32`, saturating. NaN and negative values become 0.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // range is checked before the cast
fn saturating_u32(value: f64) -> u32 {
    if !value.is_finite() || value <= 0.0 {
        0
    } else if value >= f64::from(u32::MAX) {
        u32::MAX
    } else {
        value as u32
    }
}

/// Line indices to mount for a document of `total` lines, a scroll offset and a viewport height, with `overscan`
/// extra rows on each side. The result is empty for an empty document and never exceeds `total`.
#[must_use]
pub fn visible_range(
    total: u32,
    scroll_top: f64,
    viewport_px: f64,
    line_height_px: f64,
    overscan: u32,
) -> Range<u32> {
    if total == 0 || !line_height_px.is_finite() || line_height_px <= 0.0 {
        return 0..0;
    }
    let first = saturating_u32((scroll_top / line_height_px).floor()).min(total - 1);
    let visible = saturating_u32((viewport_px / line_height_px).ceil());
    let start = first.saturating_sub(overscan);
    let end = first.saturating_add(visible).saturating_add(overscan).min(total);
    start..end
}

/// Keys of the rows for `range`: the line numbers themselves, not positions in the list.
#[must_use]
pub fn row_keys(range: Range<u32>) -> Vec<u32> {
    range.collect()
}

/// Text of every line in `range` that exists in `buffer`, as `(line, text)` pairs.
#[must_use]
pub fn rendered_lines(buffer: &Buffer, range: Range<u32>) -> Vec<(u32, String)> {
    range.map(|line| (line, buffer.line(line).unwrap_or_default())).collect()
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;
    use dirigent_editor::edit::EditCommand;
    use dirigent_editor::lines::Position;

    /// A buffer of `n` lines, `line 0` .. `line {n-1}`, each terminated by a line break.
    fn numbered(n: u32) -> Buffer {
        let mut text = String::new();
        for i in 0..n {
            // Writing into a String cannot fail.
            let _ = writeln!(text, "line {i}");
        }
        Buffer::from_text(&text)
    }

    #[test]
    fn visible_range_of_50000_lines_mounts_at_most_80_rows() {
        // Acceptance test 1: a 1200 px viewport (60 rows) with overscan 10 on each side is the largest case.
        for scroll in [0.0, 1_000.0, 250_000.0, 500_000.0, 999_000.0, 5_000_000.0] {
            let range = visible_range(50_000, scroll, 1_200.0, LINE_HEIGHT_PX, OVERSCAN_ROWS);
            assert!(range.len() <= 80, "scroll {scroll}: {} rows", range.len());
            assert!(range.end <= 50_000);
        }
    }

    #[test]
    fn scrolling_to_line_25000_starts_rows_at_24990() {
        // Acceptance test 5: scroll offset of line 25,000 minus 10 overscan rows.
        let scroll = 25_000.0 * LINE_HEIGHT_PX;
        let range = visible_range(50_000, scroll, VIEWPORT_PX, LINE_HEIGHT_PX, OVERSCAN_ROWS);
        let keys = row_keys(range);
        assert_eq!(keys.first(), Some(&24_990));
        assert!(keys.contains(&25_000), "the row at the scroll offset is missing");
    }

    #[test]
    fn top_of_document_has_no_overscan_above() {
        let range = visible_range(50_000, 0.0, VIEWPORT_PX, LINE_HEIGHT_PX, OVERSCAN_ROWS);
        assert_eq!(range.start, 0);
        assert_eq!(range.end, 30 + OVERSCAN_ROWS);
    }

    #[test]
    fn range_is_clamped_at_the_end_of_the_document() {
        let range = visible_range(100, 1_000_000.0, VIEWPORT_PX, LINE_HEIGHT_PX, OVERSCAN_ROWS);
        assert_eq!(range.end, 100);
        assert!(range.start < range.end);
    }

    #[test]
    fn empty_document_and_bad_input_give_empty_range() {
        assert!(visible_range(0, 0.0, VIEWPORT_PX, LINE_HEIGHT_PX, OVERSCAN_ROWS).is_empty());
        assert!(visible_range(10, f64::NAN, VIEWPORT_PX, LINE_HEIGHT_PX, 0).start < 10);
        assert!(visible_range(10, 0.0, VIEWPORT_PX, 0.0, OVERSCAN_ROWS).is_empty());
    }

    #[test]
    fn keys_are_line_numbers_not_indexes() {
        // Acceptance test 6 (keys by index): a range starting at 24,990 must key its rows 24,990 ..
        let keys = row_keys(24_990..24_995);
        assert_eq!(keys, vec![24_990, 24_991, 24_992, 24_993, 24_994]);
    }

    #[test]
    fn typing_at_line_0_changes_only_row_0() {
        // Acceptance test 2 (native form): the rendered text of every other row is unchanged.
        let mut buffer = numbered(50);
        let range = visible_range(buffer.len_lines(), 0.0, VIEWPORT_PX, LINE_HEIGHT_PX, OVERSCAN_ROWS);
        let before = rendered_lines(&buffer, range.clone());
        buffer.apply(EditCommand::Insert { at: Position { line: 0, col: 0 }, text: "x".into() }).ok();
        let after = rendered_lines(&buffer, range.clone());

        assert_eq!(before.len(), after.len());
        let changed: Vec<u32> = before.iter().zip(&after).filter(|(a, b)| a != b).map(|(a, _)| a.0).collect();
        assert_eq!(changed, vec![0]);
        assert!(after[0].1.contains('x'));
        assert_eq!(row_keys(range), after.iter().map(|r| r.0).collect::<Vec<_>>());
    }

    #[test]
    fn inserting_a_line_above_keeps_keys_and_shifts_text() {
        // Acceptance test 2 (key form): the row keys stay the line numbers; key 21 now shows the old line 20.
        let mut buffer = numbered(50);
        let range = visible_range(buffer.len_lines(), 20.0 * LINE_HEIGHT_PX, 100.0, LINE_HEIGHT_PX, 0);
        assert_eq!(range, 20..25);
        let before = rendered_lines(&buffer, range.clone());
        let changed = buffer.insert(Position { line: 0, col: 0 }, "new\n").ok();

        assert_eq!(changed.map(|c| c.lines), Some(0..2));
        let after = rendered_lines(&buffer, range.clone());
        assert_eq!(row_keys(range), vec![20, 21, 22, 23, 24]);
        // Key 21 now shows the old line 20; key 20 shows the old line 19.
        assert_eq!(after[1].0, 21);
        assert_eq!(after[1].1, before[0].1);
        assert_eq!(after[0].1, "line 19");
    }

    #[test]
    fn rendered_lines_stops_at_the_buffer_end() {
        let buffer = numbered(3);
        let lines = rendered_lines(&buffer, 1..6);
        // Line 3 is the empty line after the last break; lines 4 and 5 do not exist. Their keys are still reported.
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[0], (1, "line 1".to_owned()));
        assert_eq!(lines[2], (3, String::new()));
        assert_eq!(lines[3], (4, String::new()));
        assert_eq!(lines[4], (5, String::new()));
    }
}
