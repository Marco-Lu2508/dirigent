//! The "Attach to next prompt" flow and selection text: a selection over grid points becomes the range request sent to
//! the server, and the text the browser copies. Pure code: no DOM and no network here.

use dirigent_protocol::api::{TermExtract, TermPos};
use dirigent_types::AttachExcerpt;

use super::grid::Selection;
use super::mirror::{Cell, Mirror};

/// Converts a selection to the range body of `TERM_EXTRACT`. The selection is put in reading order first, so `from` is
/// never after `to`. The end column stays inclusive, as the protocol defines it.
#[must_use]
pub fn extract_request(selection: &Selection) -> TermExtract {
    let (start, end) = if selection.start <= selection.end {
        (selection.start, selection.end)
    } else {
        (selection.end, selection.start)
    };
    TermExtract {
        from: TermPos { row: to_u16(start.0), col: to_u16(start.1) },
        to: TermPos { row: to_u16(end.0), col: to_u16(end.1) },
    }
}

/// Saturating conversion of a grid index; indices above `u16::MAX` cannot occur on a screen of at most 500 cells.
fn to_u16(value: usize) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

/// Text of the selected cells, for the clipboard: rows joined with `\n`, wide-character spacers skipped, trailing
/// blanks trimmed per row. The result matches what the server's `TERM_EXTRACT` returns for the same range.
#[must_use]
pub fn selection_text(mirror: &Mirror, selection: &Selection) -> String {
    let cols = usize::from(mirror.cols);
    let mut rows = Vec::new();
    for (row, cells) in mirror.cells.iter().enumerate() {
        let Some(range) = selection.row_range(row, cols) else {
            continue;
        };
        rows.push(row_text(cells, range));
    }
    rows.join("\n")
}

/// The text of one row over a column range, with spacers and trailing blanks left out.
fn row_text(cells: &[Cell], range: std::ops::Range<usize>) -> String {
    let text: String = cells
        .iter()
        .enumerate()
        .filter(|(col, cell)| range.contains(col) && cell.width != 0)
        .map(|(_, cell)| cell.ch)
        .collect();
    text.trim_end_matches(' ').to_owned()
}

/// The notice shown after an attachment is stored: its size, and a warning when the selection was cut.
#[must_use]
pub fn attach_notice(excerpt: &AttachExcerpt) -> String {
    if excerpt.truncated {
        format!(
            "Attached {} bytes of terminal output to the next prompt. The selection was cut at 64 KiB.",
            excerpt.bytes
        )
    } else {
        format!("Attached {} bytes of terminal output to the next prompt.", excerpt.bytes)
    }
}

#[cfg(test)]
mod tests {
    use dirigent_types::{Color, CursorState, RowDamage, TermFrame, TerminalId};
    use unicode_width::UnicodeWidthChar;

    use super::*;

    fn screen(rows: &[&str]) -> Mirror {
        // Columns are display width: a wide character takes two cells.
        let width = |r: &str| -> usize { r.chars().map(|c| UnicodeWidthChar::width(c).unwrap_or(1)).sum() };
        let cols = rows.iter().map(|r| width(r)).max().unwrap_or(1).max(1);
        let mut mirror =
            Mirror::new(u16::try_from(cols).unwrap_or(u16::MAX), u16::try_from(rows.len()).unwrap_or(1));
        let damage = rows
            .iter()
            .enumerate()
            .map(|(i, text)| RowDamage {
                row: u16::try_from(i).unwrap_or(0),
                runs: vec![dirigent_types::CellRun {
                    col: 0,
                    text: (*text).to_owned(),
                    fg: Color::Default,
                    bg: Color::Default,
                    flags: 0,
                }],
            })
            .collect();
        let frame = TermFrame {
            seq: 1,
            rows: damage,
            cursor: CursorState { row: 0, col: 0, visible: true },
            alt_screen: false,
        };
        assert_eq!(mirror.apply_frame(frame), super::super::mirror::ApplyOutcome::Applied);
        mirror
    }

    #[test]
    fn selection_text_trims_trailing_blanks_and_joins_rows() {
        let mirror = screen(&["hello   ", "world"]);
        let sel = Selection { start: (0, 0), end: (1, 4) };
        assert_eq!(selection_text(&mirror, &sel), "hello\nworld");
    }

    #[test]
    fn selection_text_skips_wide_character_spacers() {
        let mirror = screen(&["a你b"]);
        let sel = Selection { start: (0, 0), end: (0, 3) };
        assert_eq!(selection_text(&mirror, &sel), "a你b");
    }

    #[test]
    fn extract_request_is_in_reading_order() {
        let sel = Selection { start: (2, 5), end: (0, 1) };
        let req = extract_request(&sel);
        assert_eq!(req.from, TermPos { row: 0, col: 1 });
        assert_eq!(req.to, TermPos { row: 2, col: 5 });
    }

    #[test]
    fn attach_notice_names_the_cut() {
        let excerpt =
            AttachExcerpt { terminal: TerminalId::new("t"), bytes: 10, truncated: true, text: String::new() };
        assert!(attach_notice(&excerpt).contains("cut"));
    }
}
