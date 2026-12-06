//! VT emulator wrapper around `alacritty_terminal`: feed bytes, resize, damage tracking.
//!
//! All use of `alacritty_terminal` for the grid lives in this module and in `frame.rs`, so an upgrade of the pinned
//! version touches these two files only.

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Cell;
use alacritty_terminal::term::{Config, LineDamageBounds, Term, TermDamage, TermMode};
use alacritty_terminal::vte::ansi::Processor;
use dirigent_types::{CellRun, CursorState, RowDamage, TermSize};

use crate::frame::{is_spacer, row_runs};

/// A cell position on the visible screen: `row` and `col` both start at 0 at the top left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridPoint {
    /// Row, starting at 0.
    pub row: u16,
    /// Column, starting at 0.
    pub col: u16,
}

/// Grid dimensions handed to `Term`. The history length is set through [`Config::scrolling_history`].
#[derive(Debug, Clone, Copy)]
struct Dims {
    cols: usize,
    rows: usize,
}

impl Dims {
    fn of(size: TermSize) -> Self {
        Self { cols: usize::from(size.cols), rows: usize::from(size.rows) }
    }
}

impl Dimensions for Dims {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

/// Event sink of the emulator. Terminal events (bell, title, colour queries) are ignored in P2.
pub struct Listener;

impl EventListener for Listener {}

/// Wraps an `alacritty_terminal` [`Term`] and its VT parser; one instance per terminal session.
pub struct Emulator {
    term: Term<Listener>,
    parser: Processor,
    size: TermSize,
    /// Runs of each visible row as last reported by `take_damage`, one entry per row. Alacritty always reports the
    /// cursor line as damaged, so the damage set is a candidate list; this shadow decides which rows really changed.
    shown: Vec<Vec<CellRun>>,
}

/// Converts a count or index to `u16`, saturating at `u16::MAX`.
pub(crate) fn to_u16(value: usize) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

impl Emulator {
    /// Creates an emulator with `size` visible cells and `scrollback` history lines.
    #[must_use]
    pub fn new(size: TermSize, scrollback: u32) -> Self {
        let config = Config {
            scrolling_history: usize::try_from(scrollback).unwrap_or(usize::MAX),
            ..Config::default()
        };
        let mut term = Term::new(config, &Dims::of(size), Listener);
        // A fresh term reports full damage; start from a clean state so the first frame holds only real output.
        term.reset_damage();
        let shown = vec![Vec::new(); usize::from(size.rows)];
        Self { term, parser: Processor::new(), size, shown }
    }

    /// Feeds raw PTY bytes through the VT parser into the grid.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
    }

    /// Resizes the visible screen. The emulator reflows the content.
    pub fn resize(&mut self, size: TermSize) {
        self.term.resize(Dims::of(size));
        self.size = size;
        // Nothing has been shown at the new size yet; the next damage reports every non-empty row once.
        self.shown = vec![Vec::new(); usize::from(size.rows)];
    }

    /// The visible size in cells.
    #[must_use]
    pub fn size(&self) -> TermSize {
        self.size
    }

    /// Returns the rows whose content changed since the previous call, with their full colour runs, in row order,
    /// and resets the damage. A row damaged only by the cursor (no change in its cells) is not returned.
    pub fn take_damage(&mut self) -> Vec<RowDamage> {
        let cols = usize::from(self.size.cols);
        let rows = usize::from(self.size.rows);
        let candidates: Vec<usize> = match self.term.damage() {
            TermDamage::Full => (0..rows).collect(),
            TermDamage::Partial(lines) => lines.map(|b: LineDamageBounds| b.line).collect(),
        };
        self.term.reset_damage();
        let mut candidates = candidates;
        candidates.sort_unstable();
        candidates.dedup();
        let mut out = Vec::new();
        for row in candidates {
            if row >= rows || cols == 0 {
                continue;
            }
            let runs = row_runs(self, row, 0, cols - 1);
            if let Some(shown) = self.shown.get_mut(row)
                && *shown != runs
            {
                shown.clone_from(&runs);
                out.push(RowDamage { row: to_u16(row), runs });
            }
        }
        out
    }

    /// The cursor position and visibility.
    #[must_use]
    pub fn cursor(&self) -> CursorState {
        let point = self.term.grid().cursor.point;
        CursorState {
            row: u16::try_from(point.line.0).unwrap_or(0),
            col: to_u16(point.column.0),
            visible: self.term.mode().contains(TermMode::SHOW_CURSOR),
        }
    }

    /// Whether the alternate screen (`?1049`) is active.
    #[must_use]
    pub fn alt_screen(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    /// Number of scrollback lines above the visible screen.
    #[must_use]
    pub fn history_lines(&self) -> usize {
        self.term.grid().history_size()
    }

    /// The cell at visible `row` and `col`, or `None` outside the screen.
    pub(crate) fn cell(&self, row: usize, col: usize) -> Option<&Cell> {
        let grid = self.term.grid();
        if row >= grid.screen_lines() || col >= grid.columns() {
            return None;
        }
        let line = i32::try_from(row).ok()?;
        Some(&grid[Point::new(Line(line), Column(col))])
    }

    /// Plain text from `from` (inclusive) to `to` (exclusive column, on the last row), rows joined with `\n`.
    /// Spacer cells of wide characters are skipped, trailing spaces are trimmed per row, and the result is cut to
    /// at most `max_bytes` bytes at a character boundary. No ANSI sequences are emitted.
    #[must_use]
    pub fn text_range(&self, from: GridPoint, to: GridPoint, max_bytes: usize) -> String {
        let rows = usize::from(self.size.rows);
        let cols = usize::from(self.size.cols);
        let first = usize::from(from.row);
        let last = usize::from(to.row).min(rows.saturating_sub(1));
        let mut out = String::new();
        if rows == 0 || first > last {
            return out;
        }
        for row in first..=last {
            let start = if row == first { usize::from(from.col) } else { 0 };
            let end = if row == last { usize::from(to.col).min(cols) } else { cols };
            let mut line = String::new();
            for col in start..end {
                if let Some(cell) = self.cell(row, col)
                    && !is_spacer(cell)
                {
                    line.push(cell.c);
                }
            }
            if row != first {
                out.push('\n');
            }
            out.push_str(line.trim_end_matches(' '));
        }
        let mut cut = max_bytes.min(out.len());
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
        out
    }
}
