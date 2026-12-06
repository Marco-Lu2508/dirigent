//! Client mirror of one terminal screen. It applies the wire frames of `dirigent-term` (TERM4) in `seq` order and reports
//! a gap when a frame does not follow the last applied one. Pure code: no browser calls live here.

use dirigent_types::{Color, CursorState, RowDamage, TermFrame, TermSnapshot};
use unicode_width::UnicodeWidthChar;

/// Attribute bit of the wire flags: inverse video (`alacritty_terminal::term::cell::Flags::INVERSE`).
pub const FLAG_INVERSE: u16 = 0b0000_0000_0000_0001;
/// Attribute bit of the wire flags: bold (`Flags::BOLD`).
pub const FLAG_BOLD: u16 = 0b0000_0000_0000_0010;
/// Attribute bit of the wire flags: italic (`Flags::ITALIC`).
pub const FLAG_ITALIC: u16 = 0b0000_0000_0000_0100;
/// Attribute bit of the wire flags: underline (`Flags::UNDERLINE`).
pub const FLAG_UNDERLINE: u16 = 0b0000_0000_0000_1000;

/// One character cell of the mirror.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    /// The character shown.
    pub ch: char,
    /// Columns the cell occupies: `1` for normal, `2` for the lead of a wide character, `0` for its spacer.
    pub width: u8,
    /// Foreground colour.
    pub fg: Color,
    /// Background colour.
    pub bg: Color,
    /// Attribute bits, as the wire reports them.
    pub flags: u16,
}

impl Cell {
    /// A default blank cell.
    pub const BLANK: Self = Self { ch: ' ', width: 1, fg: Color::Default, bg: Color::Default, flags: 0 };
}

/// Result of applying one frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// The frame followed the last applied one and was applied.
    Applied,
    /// The frame does not follow the last applied one; nothing changed. The client requests a snapshot.
    Gap {
        /// The sequence number the mirror was waiting for.
        expected: u64,
    },
}

/// The client grid of one terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mirror {
    /// Number of columns.
    pub cols: u16,
    /// Number of rows.
    pub rows: u16,
    /// Rows of cells, top first; each row has `cols` entries.
    pub cells: Vec<Vec<Cell>>,
    /// Sequence number of the last applied frame or snapshot; `0` before the first one.
    pub seq: u64,
    /// Cursor position and visibility.
    pub cursor: CursorState,
    /// Whether the alternate screen is active.
    pub alt_screen: bool,
    /// Scrollback lines above the visible screen.
    pub history_lines: u32,
}

impl Mirror {
    /// An empty mirror of the given size. Its sequence number is `0`.
    #[must_use]
    pub fn new(cols: u16, rows: u16) -> Self {
        let mut mirror = Self {
            cols: 0,
            rows: 0,
            cells: Vec::new(),
            seq: 0,
            cursor: CursorState { row: 0, col: 0, visible: true },
            alt_screen: false,
            history_lines: 0,
        };
        mirror.resize(cols, rows);
        mirror
    }

    /// Resizes the grid and clears it.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.cols = cols;
        self.rows = rows;
        self.cells = (0..rows).map(|_| vec![Cell::BLANK; usize::from(cols)]).collect();
    }

    /// Applies a frame. Only the frame whose `seq` is one more than the last applied one is applied; any other frame
    /// leaves the mirror unchanged and returns [`ApplyOutcome::Gap`].
    #[allow(clippy::needless_pass_by_value)] // By value as the TERM11 spec signature says; callers hand over the decoded frame.
    pub fn apply_frame(&mut self, frame: TermFrame) -> ApplyOutcome {
        let expected = self.seq + 1;
        if frame.seq != expected {
            return ApplyOutcome::Gap { expected };
        }
        for row in &frame.rows {
            self.apply_row(row);
        }
        self.cursor = frame.cursor;
        self.alt_screen = frame.alt_screen;
        self.seq = frame.seq;
        ApplyOutcome::Applied
    }

    /// Replaces the grid with a snapshot and takes its sequence number.
    #[allow(clippy::needless_pass_by_value)] // By value as the TERM11 spec signature says.
    pub fn apply_snapshot(&mut self, snap: TermSnapshot) {
        self.resize(snap.cols, snap.rows);
        for row in &snap.rows_content {
            self.apply_row(row);
        }
        self.cursor = snap.cursor;
        self.alt_screen = snap.alt_screen;
        self.history_lines = snap.history_lines;
        self.seq = snap.seq;
    }

    /// Clears the row and writes its runs. The wire sends whole rows, so cells not in a run stay blank.
    fn apply_row(&mut self, row: &RowDamage) {
        let Some(cells) = self.cells.get_mut(usize::from(row.row)) else {
            return;
        };
        cells.fill(Cell::BLANK);
        for run in &row.runs {
            let mut col = usize::from(run.col);
            for ch in run.text.chars() {
                if col >= cells.len() {
                    return;
                }
                let width = if UnicodeWidthChar::width(ch) == Some(2) { 2 } else { 1 };
                cells[col] = Cell { ch, width, fg: run.fg, bg: run.bg, flags: run.flags };
                if width == 2 && col + 1 < cells.len() {
                    cells[col + 1] = Cell { ch: ' ', width: 0, fg: run.fg, bg: run.bg, flags: run.flags };
                }
                col += usize::from(width);
            }
        }
    }

    /// The visible text of row `row`, spacers left out. Empty when the row does not exist.
    #[must_use]
    pub fn row_text(&self, row: usize) -> String {
        self.cells.get(row).map_or_else(String::new, |cells| {
            cells.iter().filter(|cell| cell.width != 0).map(|cell| cell.ch).collect()
        })
    }
}
