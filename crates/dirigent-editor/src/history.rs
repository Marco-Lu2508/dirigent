//! Undo and redo. Each step stores the commands that revert it; typing within a window merges into one step.

use std::collections::VecDeque;

use crate::buffer::{Buffer, Changed, union_lines};
use crate::edit::EditCommand;
use crate::error::EditorError;

/// Consecutive inserts on one line within this many milliseconds form one undo step.
pub const MERGE_WINDOW_MS: u64 = 500;
/// Maximum number of undo steps; the oldest step is dropped first.
pub const HISTORY_DEPTH: usize = 10_000;

/// Undo and redo stacks for one buffer. Each stack entry is a list of commands applied in order.
#[derive(Debug, Clone, Default)]
pub struct History {
    undo_stack: VecDeque<Vec<EditCommand>>,
    redo_stack: Vec<Vec<EditCommand>>,
    /// Line and time of the last insert, while the newest undo step may still absorb typing.
    merge: Option<(u32, u64)>,
}

impl History {
    /// Empty history.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of undo steps currently stored.
    #[must_use]
    pub fn depth(&self) -> usize {
        self.undo_stack.len()
    }

    /// Applies `cmd` to `buf` and records it. `now_ms` is a caller-supplied monotonic clock in milliseconds.
    /// A new command clears the redo stack. A failed command leaves buffer and history unchanged.
    ///
    /// # Errors
    ///
    /// Returns the error of `Buffer::apply` if the command is out of range.
    pub fn apply(&mut self, buf: &mut Buffer, cmd: EditCommand, now_ms: u64) -> Result<Changed, EditorError> {
        let insert_line = match &cmd {
            EditCommand::Insert { at, .. } => Some(at.line),
            EditCommand::Delete { .. } | EditCommand::Replace { .. } => None,
        };
        let (changed, undo) = buf.apply_with_inverse(cmd)?;
        self.redo_stack.clear();
        let continues_typing = match (insert_line, self.merge) {
            (Some(line), Some((last_line, last_ms))) => {
                line == last_line && now_ms.saturating_sub(last_ms) <= MERGE_WINDOW_MS
            }
            _ => false,
        };
        match self.undo_stack.back_mut().filter(|_| continues_typing) {
            Some(top) => {
                // The new command happened last, so its undo runs first.
                let mut merged = undo;
                merged.append(top);
                *top = merged;
            }
            None => self.push_undo(undo),
        }
        self.merge = insert_line.map(|line| (line, now_ms));
        Ok(changed)
    }

    /// Reverts the newest undo step. Returns `Ok(None)` when there is nothing to undo.
    ///
    /// # Errors
    ///
    /// Returns an error if a revert command fails; the buffer may then be partially reverted.
    pub fn undo(&mut self, buf: &mut Buffer) -> Result<Option<Changed>, EditorError> {
        let Some(step) = self.undo_stack.pop_back() else {
            return Ok(None);
        };
        match replay(buf, &step) {
            Ok((redo, changed)) => {
                self.redo_stack.push(redo);
                self.merge = None;
                Ok(Some(changed))
            }
            Err(err) => {
                self.undo_stack.push_back(step);
                Err(err)
            }
        }
    }

    /// Re-applies the most recently undone step. Returns `Ok(None)` when there is nothing to redo.
    ///
    /// # Errors
    ///
    /// Returns an error if a command fails; the buffer may then be partially re-applied.
    pub fn redo(&mut self, buf: &mut Buffer) -> Result<Option<Changed>, EditorError> {
        let Some(step) = self.redo_stack.pop() else {
            return Ok(None);
        };
        match replay(buf, &step) {
            Ok((undo, changed)) => {
                self.push_undo(undo);
                self.merge = None;
                Ok(Some(changed))
            }
            Err(err) => {
                self.redo_stack.push(step);
                Err(err)
            }
        }
    }

    fn push_undo(&mut self, step: Vec<EditCommand>) {
        self.undo_stack.push_back(step);
        while self.undo_stack.len() > HISTORY_DEPTH {
            self.undo_stack.pop_front();
        }
    }
}

/// Applies `cmds` in order. Returns the commands that revert them (in application order) and the changed lines.
fn replay(buf: &mut Buffer, cmds: &[EditCommand]) -> Result<(Vec<EditCommand>, Changed), EditorError> {
    let mut groups = Vec::with_capacity(cmds.len());
    let mut lines = None;
    for cmd in cmds {
        let (changed, undo) = buf.apply_with_inverse(cmd.clone())?;
        lines = Some(match lines {
            Some(acc) => union_lines(acc, changed.lines),
            None => changed.lines,
        });
        groups.push(undo);
    }
    let inverse = groups.into_iter().rev().flatten().collect();
    Ok((inverse, Changed { lines: lines.unwrap_or(0..0) }))
}
