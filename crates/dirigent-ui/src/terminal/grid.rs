//! Cell-grid renderer: turns a [`Mirror`] into rows of colour runs. Terminal text only ever becomes text; colours come
//! from the fixed palette below and from numbers, never from terminal bytes. Pure code: the Leptos view is in `mod.rs`.

use std::ops::Range;

use dirigent_types::Color;

use super::mirror::{Cell, FLAG_BOLD, FLAG_INVERSE, FLAG_ITALIC, FLAG_UNDERLINE, Mirror};

/// The 16 ANSI colours (xterm defaults). Indices 16 to 255 are computed from these rules: a 6x6x6 cube and 24 greys.
pub const BASE16: [(u8, u8, u8); 16] = [
    (0x00, 0x00, 0x00),
    (0xcd, 0x00, 0x00),
    (0x00, 0xcd, 0x00),
    (0xcd, 0xcd, 0x00),
    (0x00, 0x00, 0xee),
    (0xcd, 0x00, 0xcd),
    (0x00, 0xcd, 0xcd),
    (0xe5, 0xe5, 0xe5),
    (0x7f, 0x7f, 0x7f),
    (0xff, 0x00, 0x00),
    (0x00, 0xff, 0x00),
    (0xff, 0xff, 0x00),
    (0x5c, 0x5c, 0xff),
    (0xff, 0x00, 0xff),
    (0x00, 0xff, 0xff),
    (0xff, 0xff, 0xff),
];

/// The levels of the 6x6x6 colour cube.
const CUBE_LEVELS: [u8; 6] = [0x00, 0x5f, 0x87, 0xaf, 0xd7, 0xff];

/// RGB of a 256-colour palette index.
#[must_use]
pub fn palette_rgb(index: u8) -> (u8, u8, u8) {
    match index {
        0..=15 => BASE16[usize::from(index)],
        16..=231 => {
            let n = index - 16;
            let r = CUBE_LEVELS[usize::from(n / 36)];
            let g = CUBE_LEVELS[usize::from((n % 36) / 6)];
            let b = CUBE_LEVELS[usize::from(n % 6)];
            (r, g, b)
        }
        232..=255 => {
            let level = 8 + 10 * (index - 232);
            (level, level, level)
        }
    }
}

/// CSS hex colour of a wire colour, or `None` for the terminal default (the theme decides that colour).
#[must_use]
pub fn css_color(color: Color) -> Option<String> {
    let (r, g, b) = match color {
        Color::Default => return None,
        Color::Indexed(index) => palette_rgb(index),
        Color::Rgb(r, g, b) => (r, g, b),
    };
    Some(format!("#{r:02x}{g:02x}{b:02x}"))
}

/// A run of cells of one row that share colours and attributes, ready to render as one text node.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // The four attributes are independent: a run can be bold and inverse at once.
pub struct Run {
    /// Column of the first cell.
    pub col: usize,
    /// Text of the run; spacers of wide characters are not included.
    pub text: String,
    /// CSS foreground colour, `None` for the theme default.
    pub fg: Option<String>,
    /// CSS background colour, `None` for the theme default.
    pub bg: Option<String>,
    /// Bold, italic, underline and inverse flags, as the wire reports them.
    pub bold: bool,
    /// Italic.
    pub italic: bool,
    /// Underline.
    pub underline: bool,
    /// Inverse video: the renderer swaps fg and bg.
    pub inverse: bool,
}

/// Whether two cells can share a run.
fn same_style(a: &Cell, b: &Cell) -> bool {
    a.fg == b.fg && a.bg == b.bg && a.flags == b.flags
}

/// Whether a cell is a plain space with default colours and no attributes.
fn is_default_blank(cell: &Cell) -> bool {
    cell.ch == ' ' && cell.fg == Color::Default && cell.bg == Color::Default && cell.flags == 0
}

/// Builds the runs of one row. Spacers are skipped and the run's column is the column of its first cell.
#[must_use]
pub fn row_runs(cells: &[Cell]) -> Vec<Run> {
    // Trailing default blanks carry no information (same rule as the server's `row_runs`), so they make no runs.
    let Some(last) = cells.iter().rposition(|cell| !is_default_blank(cell)) else {
        return Vec::new();
    };
    let mut runs: Vec<(Run, Cell)> = Vec::new();
    for (col, cell) in cells.iter().enumerate().take(last + 1) {
        if cell.width == 0 {
            continue;
        }
        match runs.last_mut() {
            Some((run, style)) if same_style(style, cell) => run.text.push(cell.ch),
            _ => runs.push((
                Run {
                    col,
                    text: cell.ch.to_string(),
                    fg: css_color(cell.fg),
                    bg: css_color(cell.bg),
                    bold: cell.flags & FLAG_BOLD != 0,
                    italic: cell.flags & FLAG_ITALIC != 0,
                    underline: cell.flags & FLAG_UNDERLINE != 0,
                    inverse: cell.flags & FLAG_INVERSE != 0,
                },
                *cell,
            )),
        }
    }
    runs.into_iter().map(|(run, _)| run).collect()
}

/// Builds the runs of every row of the mirror.
#[must_use]
pub fn grid_runs(mirror: &Mirror) -> Vec<Vec<Run>> {
    mirror.cells.iter().map(|cells| row_runs(cells)).collect()
}

/// Columns of a selection over grid points: rows `start.0..=end.0`, each row from its first to its last column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    /// Start point as (row, col).
    pub start: (usize, usize),
    /// End point as (row, col), inclusive.
    pub end: (usize, usize),
}

impl Selection {
    /// Whether the grid point lies in the selection. Points are compared in reading order.
    #[must_use]
    pub fn contains(&self, row: usize, col: usize) -> bool {
        let (start, end) =
            if self.start <= self.end { (self.start, self.end) } else { (self.end, self.start) };
        (row, col) >= start && (row, col) <= end
    }

    /// Column range of the selection in `row`, if the row is selected at all.
    #[must_use]
    pub fn row_range(&self, row: usize, cols: usize) -> Option<Range<usize>> {
        let (start, end) =
            if self.start <= self.end { (self.start, self.end) } else { (self.end, self.start) };
        if row < start.0 || row > end.0 || cols == 0 {
            return None;
        }
        let from = if row == start.0 { start.1 } else { 0 };
        let to = if row == end.0 { end.1 } else { cols - 1 };
        Some(from..to.min(cols - 1) + 1)
    }
}
