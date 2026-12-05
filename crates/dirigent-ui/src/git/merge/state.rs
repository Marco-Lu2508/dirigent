//! State of the merge editor: the chunk choices, the composed result, focus, manual edits and undo history.
//!
//! Pure logic over `dirigent_types::merge` and `dirigent_diff::compose`; no signals and no web types.

#![allow(dead_code)] // The editor component arrives with GIT32.

use dirigent_diff::compose::{compose, default_choices};
use dirigent_types::merge::{ChunkChoice, ChunkKind, Composed, MergeModel};

/// Most undo steps kept; the oldest step is dropped beyond this.
const HISTORY_LIMIT: usize = 100;

/// The side that `accept_all` takes for every conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// Our lines.
    Ours,
    /// Their lines.
    Theirs,
}

/// Why a choice was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeStateError {
    /// The chunk index is past the end of the model.
    OutOfRange,
    /// The chunk is `Stable`, so there is nothing to choose.
    NotAConflict,
    /// A manual edit freezes the choices until it is discarded.
    Frozen,
}

/// The editable state of one three-way merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeState {
    model: MergeModel,
    choices: Vec<ChunkChoice>,
    composed: Composed,
    focus: Option<usize>,
    edited: Option<String>,
    undo: Vec<Vec<ChunkChoice>>,
    redo: Vec<Vec<ChunkChoice>>,
}

impl MergeState {
    /// Starts from the automatic choices, with the focus on the first conflict.
    #[must_use]
    pub fn new(model: MergeModel) -> Self {
        let choices = default_choices(&model);
        let composed = compose(&model, &choices);
        let focus = first_conflict(&model);
        Self { model, choices, composed, focus, edited: None, undo: Vec::new(), redo: Vec::new() }
    }

    /// The merge model this state was built from.
    #[must_use]
    pub fn model(&self) -> &MergeModel {
        &self.model
    }

    /// The composed result of the current choices (not of a manual edit).
    #[must_use]
    pub fn composed(&self) -> &Composed {
        &self.composed
    }

    /// One choice per chunk, in model order.
    #[must_use]
    pub fn choices(&self) -> &[ChunkChoice] {
        &self.choices
    }

    /// Indices of the conflict chunks, in order.
    #[must_use]
    pub fn conflicts(&self) -> Vec<usize> {
        conflict_indices(&self.model)
    }

    /// Indices of the conflict chunks whose choice is still `Auto`.
    #[must_use]
    pub fn unresolved(&self) -> Vec<usize> {
        self.conflicts().into_iter().filter(|&i| self.choices.get(i) == Some(&ChunkChoice::Auto)).collect()
    }

    /// Sets the choice of one non-`Stable` chunk and records one undo step.
    ///
    /// # Errors
    ///
    /// `Frozen` while the result is edited by hand, `OutOfRange` for a bad index, `NotAConflict` for a `Stable` chunk.
    pub fn choose(&mut self, chunk: usize, choice: ChunkChoice) -> Result<(), MergeStateError> {
        if self.is_edited() {
            return Err(MergeStateError::Frozen);
        }
        let kind = self.model.chunks.get(chunk).map(|c| c.kind).ok_or(MergeStateError::OutOfRange)?;
        if kind == ChunkKind::Stable {
            return Err(MergeStateError::NotAConflict);
        }
        self.record_step();
        self.choices[chunk] = choice;
        self.refresh();
        Ok(())
    }

    /// Takes `side` for every conflict. `OursOnly`, `TheirsOnly` and `Both` chunks are left as they are.
    /// Does nothing while the result is edited by hand. One undo step.
    pub fn accept_all(&mut self, side: Side) {
        if self.is_edited() {
            return;
        }
        let picked = match side {
            Side::Ours => ChunkChoice::Ours,
            Side::Theirs => ChunkChoice::Theirs,
        };
        let conflicts = self.conflicts();
        if conflicts.is_empty() {
            return;
        }
        self.record_step();
        for index in conflicts {
            self.choices[index] = picked.clone();
        }
        self.refresh();
    }

    /// The focused chunk, if any.
    #[must_use]
    pub fn focus(&self) -> Option<usize> {
        self.focus
    }

    /// Moves the focus to the next conflict, wrapping around. `None` when there are no conflicts.
    pub fn next_conflict(&mut self) -> Option<usize> {
        let conflicts = self.conflicts();
        let next = match self.focus {
            Some(current) => {
                conflicts.iter().copied().find(|&i| i > current).or_else(|| conflicts.first().copied())
            }
            None => conflicts.first().copied(),
        };
        self.focus = next;
        next
    }

    /// Moves the focus to the previous conflict, wrapping around. `None` when there are no conflicts.
    pub fn prev_conflict(&mut self) -> Option<usize> {
        let conflicts = self.conflicts();
        let prev = match self.focus {
            Some(current) => {
                conflicts.iter().rev().copied().find(|&i| i < current).or_else(|| conflicts.last().copied())
            }
            None => conflicts.last().copied(),
        };
        self.focus = prev;
        prev
    }

    /// Reverts the last choice change. `false` when there is nothing to undo or the result is edited by hand.
    pub fn undo(&mut self) -> bool {
        if self.is_edited() {
            return false;
        }
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        let current = std::mem::replace(&mut self.choices, previous);
        push_capped(&mut self.redo, current);
        self.refresh();
        true
    }

    /// Re-applies the last undone change. `false` when there is nothing to redo or the result is edited by hand.
    pub fn redo(&mut self) -> bool {
        if self.is_edited() {
            return false;
        }
        let Some(next) = self.redo.pop() else {
            return false;
        };
        let current = std::mem::replace(&mut self.choices, next);
        push_capped(&mut self.undo, current);
        self.refresh();
        true
    }

    /// Back to the automatic choices. Drops manual edits, clears the history and focuses the first conflict.
    pub fn reset(&mut self) {
        self.choices = default_choices(&self.model);
        self.edited = None;
        self.undo.clear();
        self.redo.clear();
        self.focus = first_conflict(&self.model);
        self.refresh();
    }

    /// Replaces the result by hand. The choices are frozen until the edit is discarded.
    pub fn edit_result(&mut self, text: String) {
        self.edited = Some(text);
    }

    /// Drops the manual edit; the choices were never changed, so the composed text is shown again.
    pub fn discard_edits(&mut self) {
        self.edited = None;
    }

    /// True while the result is a manual edit.
    #[must_use]
    pub fn is_edited(&self) -> bool {
        self.edited.is_some()
    }

    /// The text to save: the manual edit when there is one, otherwise the composed text.
    #[must_use]
    pub fn result_text(&self) -> &str {
        self.edited.as_deref().unwrap_or(&self.composed.text)
    }

    /// True when the result can be saved: no unresolved conflicts for an automatic result, no conflict markers
    /// for a manual one.
    #[must_use]
    pub fn can_save(&self) -> bool {
        match &self.edited {
            Some(text) => !Self::has_markers(text),
            None => self.unresolved().is_empty(),
        }
    }

    /// True when a line is a git conflict marker: `<<<<<<< ` or `>>>>>>> ` at the start, or `=======` alone.
    #[must_use]
    pub fn has_markers(text: &str) -> bool {
        text.split('\n')
            .any(|line| line.starts_with("<<<<<<< ") || line.starts_with(">>>>>>> ") || line == "=======")
    }

    /// Recomposes the result from the current choices.
    fn refresh(&mut self) {
        self.composed = compose(&self.model, &self.choices);
    }

    /// Saves the current choices as one undo step and clears the redo history.
    fn record_step(&mut self) {
        push_capped(&mut self.undo, self.choices.clone());
        self.redo.clear();
    }
}

/// Indices of the conflict chunks, in order.
fn conflict_indices(model: &MergeModel) -> Vec<usize> {
    model.chunks.iter().enumerate().filter(|(_, c)| c.kind == ChunkKind::Conflict).map(|(i, _)| i).collect()
}

/// The first conflict chunk, if any.
fn first_conflict(model: &MergeModel) -> Option<usize> {
    conflict_indices(model).first().copied()
}

/// Pushes one step and drops the oldest steps beyond the history limit.
fn push_capped(stack: &mut Vec<Vec<ChunkChoice>>, step: Vec<ChunkChoice>) {
    stack.push(step);
    if stack.len() > HISTORY_LIMIT {
        stack.remove(0);
    }
}

#[cfg(test)]
mod tests {
    use dirigent_diff::merge3::{MergeOptions, merge3};
    use dirigent_types::merge::MergeChunk;

    use super::*;

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    fn chunk(kind: ChunkKind, base: &[&str], ours: &[&str], theirs: &[&str]) -> MergeChunk {
        MergeChunk { kind, base: strs(base), ours: strs(ours), theirs: strs(theirs) }
    }

    /// `Stable`, `Conflict`, `OursOnly`, `TheirsOnly`, `Conflict`, `Both`. Conflicts are chunks 1 and 4.
    fn fixture() -> MergeModel {
        MergeModel {
            chunks: vec![
                chunk(ChunkKind::Stable, &["a\n"], &[], &[]),
                chunk(ChunkKind::Conflict, &["b\n"], &["B1\n"], &["B2\n"]),
                chunk(ChunkKind::OursOnly, &["c\n"], &["C1\n"], &["c\n"]),
                chunk(ChunkKind::TheirsOnly, &["d\n"], &["d\n"], &["D1\n"]),
                chunk(ChunkKind::Conflict, &["e\n"], &["E1\n"], &["E2\n"]),
                chunk(ChunkKind::Both, &["f\n"], &["F1\n"], &[]),
            ],
        }
    }

    fn ok(r: Result<(), MergeStateError>) {
        assert_eq!(r, Ok(()));
    }

    #[test]
    fn new_focuses_first_conflict_and_cannot_save() {
        let s = MergeState::new(fixture());
        assert_eq!(s.focus(), Some(1));
        assert_eq!(s.conflicts(), vec![1, 4]);
        assert_eq!(s.unresolved(), s.conflicts());
        assert!(!s.can_save());
    }

    #[test]
    fn choosing_every_conflict_allows_save_and_composes() {
        let mut s = MergeState::new(fixture());
        assert_eq!(s.choose(0, ChunkChoice::Ours), Err(MergeStateError::NotAConflict));
        assert_eq!(s.choose(99, ChunkChoice::Ours), Err(MergeStateError::OutOfRange));
        ok(s.choose(1, ChunkChoice::Ours));
        assert!(!s.can_save());
        ok(s.choose(4, ChunkChoice::Theirs));
        assert!(s.unresolved().is_empty(), "every conflict has a choice");
        assert!(s.can_save());
        assert_eq!(s.composed().text, "a\nB1\nC1\nD1\nE2\nF1\n");
    }

    #[test]
    fn accept_all_takes_side_for_conflicts_only() {
        let m = fixture();
        let mut s = MergeState::new(m.clone());
        s.accept_all(Side::Ours);
        let mut want = default_choices(&m);
        want[1] = ChunkChoice::Ours;
        want[4] = ChunkChoice::Ours;
        assert_eq!(s.composed().text, compose(&m, &want).text);
        assert_eq!(s.composed().text, "a\nB1\nC1\nD1\nE1\nF1\n");
        assert_eq!(s.choices()[2], ChunkChoice::Auto);
        assert_eq!(s.choices()[3], ChunkChoice::Auto);
        assert_eq!(s.choices()[5], ChunkChoice::Auto);

        s.reset();
        s.accept_all(Side::Theirs);
        assert_eq!(s.composed().text, "a\nB2\nC1\nD1\nE2\nF1\n");
        assert_eq!(s.choices()[2], ChunkChoice::Auto);
        assert_eq!(s.choices()[5], ChunkChoice::Auto);
    }

    #[test]
    fn undo_and_redo_walk_the_history() {
        let mut s = MergeState::new(fixture());
        let steps = [
            (1, ChunkChoice::Ours),
            (4, ChunkChoice::Theirs),
            (2, ChunkChoice::Theirs),
            (3, ChunkChoice::Ours),
            (5, ChunkChoice::Ours),
        ];
        let mut texts = vec![s.composed().text.clone()];
        for (index, choice) in steps {
            ok(s.choose(index, choice));
            texts.push(s.composed().text.clone());
        }
        for _ in 0..3 {
            assert!(s.undo());
        }
        assert_eq!(s.composed().text, texts[2]);
        ok(s.choose(1, ChunkChoice::Theirs));
        assert!(!s.redo());
    }

    #[test]
    fn history_keeps_one_hundred_steps() {
        assert!(!MergeState::new(fixture()).undo());
        let mut s = MergeState::new(fixture());
        for i in 0..101 {
            let choice = if i % 2 == 0 { ChunkChoice::Ours } else { ChunkChoice::Theirs };
            ok(s.choose(1, choice));
        }
        for _ in 0..100 {
            assert!(s.undo());
        }
        assert!(!s.undo());
    }

    #[test]
    fn manual_edit_freezes_and_discard_restores() {
        let mut s = MergeState::new(fixture());
        ok(s.choose(1, ChunkChoice::Ours));
        let before = s.composed().clone();
        let choices = s.choices().to_vec();
        s.edit_result("x\n".to_owned());
        assert!(s.is_edited());
        assert_eq!(s.choose(4, ChunkChoice::Ours), Err(MergeStateError::Frozen));
        assert_eq!(s.result_text(), "x\n");
        assert!(s.can_save());
        assert_eq!(s.composed(), &before);
        s.edit_result("<<<<<<< ours\n".to_owned());
        assert!(!s.can_save());
        s.discard_edits();
        assert!(!s.is_edited());
        assert_eq!(s.composed(), &before);
        assert_eq!(s.choices(), &choices[..]);
        s.reset();
        assert_eq!(s, MergeState::new(fixture()));
    }

    #[test]
    fn conflict_navigation_wraps() {
        let mut s = MergeState::new(fixture());
        assert_eq!(s.next_conflict(), Some(4));
        assert_eq!(s.next_conflict(), Some(1));
        assert_eq!(s.prev_conflict(), Some(4));
        let stable = MergeModel { chunks: vec![chunk(ChunkKind::Stable, &["a\n"], &[], &[])] };
        let mut none = MergeState::new(stable);
        assert_eq!(none.next_conflict(), None);
        assert_eq!(none.prev_conflict(), None);
    }

    #[test]
    fn has_markers_matches_whole_marker_lines_only() {
        assert!(MergeState::has_markers("=======\n"));
        assert!(MergeState::has_markers("<<<<<<< x\n"));
        assert!(MergeState::has_markers("a\n>>>>>>> y"));
        assert!(!MergeState::has_markers("<<<<<<<x\n"));
        assert!(!MergeState::has_markers("=======x\n"));
        assert!(!MergeState::has_markers("text <<<<<<< x\n"));
    }

    #[test]
    fn merge3_fixture_resolves_through_the_state() {
        let Ok(model) = merge3("a\nb\nc\n", "a\nB\nc\n", "a\nX\nc\n", &MergeOptions::default()) else {
            panic!("fixture merges");
        };
        let mut s = MergeState::new(model);
        let conflicts = s.conflicts();
        assert_eq!(conflicts.len(), 1);
        ok(s.choose(conflicts[0], ChunkChoice::Theirs));
        assert_eq!(s.composed().text, "a\nX\nc\n");
        assert!(s.can_save());
    }
}
