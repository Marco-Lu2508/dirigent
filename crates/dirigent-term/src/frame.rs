//! Screen-diff frames: damaged rows merged into colour runs, and full snapshots.

use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::vte::ansi::{Color as AnsiColor, NamedColor};
use dirigent_types::{CellRun, Color, RowDamage, TermFrame, TermSnapshot};

use crate::emulator::{Emulator, to_u16};

/// Whether `cell` is the spacer that follows (or precedes) a wide character. Spacers are never emitted.
#[must_use]
pub fn is_spacer(cell: &Cell) -> bool {
    cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
}

/// Whether `cell` is a space with default colours and no attributes.
#[must_use]
pub fn is_default_blank(cell: &Cell) -> bool {
    cell.c == ' '
        && cell.fg == AnsiColor::Named(NamedColor::Foreground)
        && cell.bg == AnsiColor::Named(NamedColor::Background)
        && cell.flags.is_empty()
}

/// Maps an emulator colour to the wire colour. The 16 named ANSI colours become `Indexed(0..=15)`; other named
/// roles (foreground, background, cursor) map to `Default`.
#[must_use]
pub fn map_color(color: AnsiColor) -> Color {
    match color {
        AnsiColor::Spec(rgb) => Color::Rgb(rgb.r, rgb.g, rgb.b),
        AnsiColor::Indexed(index) => Color::Indexed(index),
        AnsiColor::Named(named) => {
            let index = named as usize;
            if index < 16 { Color::Indexed(u8::try_from(index).unwrap_or(0)) } else { Color::Default }
        }
    }
}

/// Builds the runs of visible `row` for columns `left..=right` (clamped to the screen). Adjacent cells with equal
/// foreground, background and flags merge into one run; spacer cells are skipped.
#[must_use]
pub(crate) fn row_runs(emu: &Emulator, row: usize, left: usize, right: usize) -> Vec<CellRun> {
    let cols = usize::from(emu.size().cols);
    if cols == 0 || left > right || left >= cols {
        return Vec::new();
    }
    let right = right.min(cols - 1);
    // Trailing default blanks carry no information; leaving them out keeps an empty row empty.
    let last =
        (left..=right).rev().find(|&col| emu.cell(row, col).is_some_and(|cell| !is_default_blank(cell)));
    let Some(last) = last else { return Vec::new() };
    let mut runs: Vec<CellRun> = Vec::new();
    for col in left..=last {
        let Some(cell) = emu.cell(row, col) else { continue };
        if is_spacer(cell) {
            continue;
        }
        let fg = map_color(cell.fg);
        let bg = map_color(cell.bg);
        let flags = cell.flags.bits();
        match runs.last_mut() {
            Some(run) if run.fg == fg && run.bg == bg && run.flags == flags => run.text.push(cell.c),
            _ => runs.push(CellRun { col: to_u16(col), text: cell.c.to_string(), fg, bg, flags }),
        }
    }
    runs
}

/// Builds the frame of the damage since the previous frame. Resets the damage of `emu`.
pub fn build_frame(seq: u64, emu: &mut Emulator) -> TermFrame {
    let rows = emu.take_damage();
    TermFrame { seq, rows, cursor: emu.cursor(), alt_screen: emu.alt_screen() }
}

/// Builds a snapshot of every visible row, the cursor and the scrollback length. Does not reset damage.
#[must_use]
pub fn build_snapshot(seq: u64, emu: &Emulator) -> TermSnapshot {
    let size = emu.size();
    let last_col = usize::from(size.cols).saturating_sub(1);
    let rows_content = (0..usize::from(size.rows))
        .map(|row| RowDamage { row: to_u16(row), runs: row_runs(emu, row, 0, last_col) })
        .collect();
    TermSnapshot {
        seq,
        cols: size.cols,
        rows: size.rows,
        rows_content,
        cursor: emu.cursor(),
        alt_screen: emu.alt_screen(),
        history_lines: u32::try_from(emu.history_lines()).unwrap_or(u32::MAX),
    }
}
