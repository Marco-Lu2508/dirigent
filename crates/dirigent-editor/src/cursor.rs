//! Multi-cursor state: a sorted set of selections, merged after every command (D4).

use crate::buffer::Buffer;
use crate::edit::{self, EditCommand};
use crate::error::EditorError;
use crate::lines::{self, Position};

/// A selection between `anchor` and `head`. `anchor == head` is a caret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Selection {
    /// Fixed end of the selection.
    pub anchor: Position,
    /// Moving end, where the caret is drawn.
    pub head: Position,
}

impl Selection {
    /// A caret (empty selection) at `pos`.
    #[must_use]
    pub fn caret(pos: Position) -> Self {
        Self { anchor: pos, head: pos }
    }

    /// The earlier of the two ends.
    #[must_use]
    pub fn start(&self) -> Position {
        self.anchor.min(self.head)
    }

    /// The later of the two ends.
    #[must_use]
    pub fn end(&self) -> Position {
        self.anchor.max(self.head)
    }

    /// True when the selection is a caret.
    #[must_use]
    pub fn is_caret(&self) -> bool {
        self.anchor == self.head
    }
}

/// Result of [`CursorSet::select_next_occurrence`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Occurrence {
    /// The selection that now covers the match.
    pub selection: Selection,
    /// True when no match lay after the last selection and the search started again at the top.
    pub wrapped: bool,
}

/// Sorted, non-overlapping set of selections. `normalise()` runs after every mutation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CursorSet {
    sel: Vec<Selection>,
}

impl CursorSet {
    /// A set holding one caret at `pos`.
    #[must_use]
    pub fn with_caret(pos: Position) -> Self {
        Self { sel: vec![Selection::caret(pos)] }
    }

    /// Builds a set from arbitrary selections; they are normalised.
    #[must_use]
    pub fn from_selections(sel: Vec<Selection>) -> Self {
        let mut set = Self { sel };
        set.normalise();
        set
    }

    /// The selections, sorted by start, with no overlaps.
    #[must_use]
    pub fn selections(&self) -> &[Selection] {
        &self.sel
    }

    /// Sorts by start and merges selections that overlap or touch. A merged selection is stored
    /// forward (anchor at its start); selections that are not merged keep their direction.
    pub fn normalise(&mut self) {
        self.sel.sort_by_key(|s| (s.start(), s.end()));
        let mut out: Vec<Selection> = Vec::with_capacity(self.sel.len());
        for s in self.sel.drain(..) {
            match out.last_mut() {
                Some(last) if s.start() <= last.end() => {
                    let end = last.end().max(s.end());
                    *last = Selection { anchor: last.start(), head: end };
                }
                _ => out.push(s),
            }
        }
        self.sel = out;
    }

    /// Adds a caret on the line below each selection's head, at the same column (clamped to the line length).
    /// Carets that would duplicate an existing selection are merged away by `normalise()`.
    pub fn add_below(&mut self, buf: &Buffer) {
        self.add_adjacent(buf, true);
    }

    /// Adds a caret on the line above each selection's head, at the same column (clamped to the line length).
    pub fn add_above(&mut self, buf: &Buffer) {
        self.add_adjacent(buf, false);
    }

    fn add_adjacent(&mut self, buf: &Buffer, below: bool) {
        let added: Vec<Selection> = self
            .sel
            .iter()
            .filter_map(|s| {
                let line = adjacent_line(s.head.line, below, buf.len_lines())?;
                let len = buf.line(line).map_or(0, |t| u32::try_from(t.chars().count()).unwrap_or(u32::MAX));
                Some(Selection::caret(Position { line, col: s.head.col.min(len) }))
            })
            .collect();
        self.sel.extend(added);
        self.normalise();
    }

    /// Selects the next occurrence of `needle` after the last selection, wrapping once to the top of the buffer.
    /// Returns `None` when `needle` is empty, spans a line break, or does not occur in the buffer.
    pub fn select_next_occurrence(&mut self, buf: &Buffer, needle: &str) -> Option<Occurrence> {
        if needle.is_empty() || needle.contains(lines::is_line_break) {
            return None;
        }
        let matches = find_all(buf, needle);
        let first = matches.first().copied()?;
        let next = self.sel.last().and_then(|last| {
            matches.iter().copied().find(|m| m.start() >= last.end() && m.start() > last.start())
        });
        let (found, wrapped) = match next {
            Some(m) => (m, false),
            None => (first, !self.sel.is_empty()),
        };
        self.sel.push(found);
        self.normalise();
        Some(Occurrence { selection: found, wrapped })
    }

    /// Replaces every selection with `text`, applying the edits in descending offset order.
    /// Each edit moves the selections after it, so every caret ends directly after its inserted text.
    ///
    /// # Errors
    ///
    /// Returns `EditorError::OutOfRange` if a selection lies outside the buffer; nothing is changed then.
    pub fn insert_text(&mut self, buf: &mut Buffer, text: &str) -> Result<(), EditorError> {
        for s in &self.sel {
            check_position(buf, s.start())?;
            check_position(buf, s.end())?;
        }
        for i in (0..self.sel.len()).rev() {
            let (start, end) = (self.sel[i].start(), self.sel[i].end());
            buf.apply(EditCommand::Replace { range: start..end, text: text.to_owned() })?;
            let new_end = edit::end_of(start, text);
            for (j, other) in self.sel.iter_mut().enumerate() {
                if j != i {
                    other.anchor = shift(other.anchor, end, new_end);
                    other.head = shift(other.head, end, new_end);
                }
            }
            self.sel[i] = Selection::caret(new_end);
        }
        self.normalise();
        Ok(())
    }
}

/// Line index next to `line`, or `None` at the buffer edge.
fn adjacent_line(line: u32, below: bool, line_count: u32) -> Option<u32> {
    if below { line.checked_add(1).filter(|n| *n < line_count) } else { line.checked_sub(1) }
}

/// Every match of `needle` in the buffer, in document order, as selections (anchor at start, head at end).
fn find_all(buf: &Buffer, needle: &str) -> Vec<Selection> {
    let needle_len = u32::try_from(needle.chars().count()).unwrap_or(u32::MAX);
    let mut out = Vec::new();
    for line in 0..buf.len_lines() {
        let Some(text) = buf.line(line) else { continue };
        for (byte, _) in text.match_indices(needle) {
            let col = u32::try_from(text[..byte].chars().count()).unwrap_or(u32::MAX);
            out.push(Selection {
                anchor: Position { line, col },
                head: Position { line, col: col.saturating_add(needle_len) },
            });
        }
    }
    out
}

/// Fails unless `pos` is inside the buffer (line exists, column at most the line's length).
fn check_position(buf: &Buffer, pos: Position) -> Result<(), EditorError> {
    let inside = buf
        .line(pos.line)
        .is_some_and(|t| usize::try_from(pos.col).is_ok_and(|col| col <= t.chars().count()));
    if inside { Ok(()) } else { Err(EditorError::OutOfRange { pos }) }
}

/// Moves `p` after an edit that replaced the text ending at `old_end` with text ending at `new_end`.
/// Positions before `old_end` are unchanged.
fn shift(p: Position, old_end: Position, new_end: Position) -> Position {
    if p < old_end {
        return p;
    }
    if p.line == old_end.line {
        Position { line: new_end.line, col: new_end.col.saturating_add(p.col.saturating_sub(old_end.col)) }
    } else {
        Position { line: p.line.saturating_sub(old_end.line).saturating_add(new_end.line), col: p.col }
    }
}
