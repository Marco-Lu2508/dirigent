//! Input handling of the editor view: the textarea-value diff, the IME composition reducer and the read-only gate.
//! Pure functions, unit-tested natively. The DOM glue in `view.rs` only forwards events here.

use dirigent_editor::buffer::{Buffer, Changed};
use dirigent_editor::edit::{self, EditCommand};
use dirigent_editor::error::EditorError;
use dirigent_editor::lines::Position;

/// Command that turns the textarea value `prev` into `next`, with `caret` the buffer position where the textarea
/// text starts. Common prefix and suffix are kept; the differing middle becomes `Insert`, `Delete` or `Replace`.
/// Returns `None` when the two values are equal.
#[must_use]
pub fn diff_to_command(prev: &str, next: &str, caret: Position) -> Option<EditCommand> {
    let a: Vec<char> = prev.chars().collect();
    let b: Vec<char> = next.chars().collect();
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let max_suffix = a.len().min(b.len()) - prefix;
    let suffix = a.iter().rev().zip(b.iter().rev()).take(max_suffix).take_while(|(x, y)| x == y).count();
    let removed: String = a[prefix..a.len() - suffix].iter().collect();
    let inserted: String = b[prefix..b.len() - suffix].iter().collect();
    if removed.is_empty() && inserted.is_empty() {
        return None;
    }
    let head: String = a[..prefix].iter().collect();
    let start = edit::end_of(caret, &head);
    let end = edit::end_of(start, &removed);
    Some(match (removed.is_empty(), inserted.is_empty()) {
        (true, _) => EditCommand::Insert { at: start, text: inserted },
        (false, true) => EditCommand::Delete { range: start..end },
        (false, false) => EditCommand::Replace { range: start..end, text: inserted },
    })
}

/// Input events of an IME composition, as the browser reports them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImeEvent<'a> {
    /// `compositionstart`.
    Start,
    /// `input` while a composition is open; the text is the provisional value.
    Input(&'a str),
    /// `compositionend` with the committed text.
    End(&'a str),
}

/// Composition state of the editor input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImeState {
    /// No composition open: input events commit at once.
    Idle,
    /// A composition is open: provisional input is suspended until `End`.
    Composing,
}

/// Advances the IME state machine. Returns the new state and the text to commit as one `Insert`, if any.
/// A whole composition commits exactly once, at `End`.
#[must_use]
pub fn ime_step(state: ImeState, event: ImeEvent<'_>) -> (ImeState, Option<String>) {
    match (state, event) {
        (_, ImeEvent::Start) | (ImeState::Composing, ImeEvent::Input(_)) => (ImeState::Composing, None),
        (ImeState::Idle, ImeEvent::Input(text)) | (_, ImeEvent::End(text)) => {
            (ImeState::Idle, non_empty(text))
        }
    }
}

fn non_empty(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

/// Applies `cmd` unless the editor is read-only. Read-only returns `Ok(None)` and leaves the buffer (and its
/// revision) untouched.
///
/// # Errors
///
/// Returns the buffer error of a rejected command; the buffer is then unchanged.
pub fn gated_apply(
    buffer: &mut Buffer,
    cmd: EditCommand,
    read_only: bool,
) -> Result<Option<Changed>, EditorError> {
    if read_only {
        return Ok(None);
    }
    buffer.apply(cmd).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(line: u32, col: u32) -> Position {
        Position { line, col }
    }

    #[test]
    fn equal_values_give_no_command() {
        assert_eq!(diff_to_command("abc", "abc", at(0, 0)), None);
    }

    #[test]
    fn appended_text_is_an_insert_at_the_caret() {
        assert_eq!(
            diff_to_command("", "x", at(0, 0)),
            Some(EditCommand::Insert { at: at(0, 0), text: "x".into() })
        );
    }

    #[test]
    fn insert_in_the_middle_keeps_prefix_and_suffix() {
        assert_eq!(
            diff_to_command("ab", "aXb", at(0, 0)),
            Some(EditCommand::Insert { at: at(0, 1), text: "X".into() })
        );
    }

    #[test]
    fn removed_text_is_a_delete() {
        assert_eq!(
            diff_to_command("abc", "ac", at(0, 0)),
            Some(EditCommand::Delete { range: at(0, 1)..at(0, 2) })
        );
    }

    #[test]
    fn changed_middle_is_a_replace() {
        assert_eq!(
            diff_to_command("abc", "aXYc", at(0, 0)),
            Some(EditCommand::Replace { range: at(0, 1)..at(0, 2), text: "XY".into() })
        );
    }

    #[test]
    fn columns_count_chars_not_bytes() {
        // "ü" is two bytes; the inserted char sits at column 1.
        assert_eq!(
            diff_to_command("a", "aü", at(0, 0)),
            Some(EditCommand::Insert { at: at(0, 1), text: "ü".into() })
        );
    }

    #[test]
    fn caret_offset_is_applied_to_the_diff() {
        assert_eq!(
            diff_to_command("", "y", at(3, 4)),
            Some(EditCommand::Insert { at: at(3, 4), text: "y".into() })
        );
    }

    #[test]
    fn ime_composition_commits_exactly_one_insert() {
        // Acceptance test 3 (state machine): start, provisional input, end with "ü" commits once.
        let mut state = ImeState::Idle;
        let mut commits = Vec::new();
        for event in [ImeEvent::Start, ImeEvent::Input("u"), ImeEvent::Input("ü"), ImeEvent::End("ü")] {
            let (next, commit) = ime_step(state, event);
            state = next;
            commits.extend(commit);
        }
        assert_eq!(commits, vec!["ü".to_owned()]);
        assert_eq!(state, ImeState::Idle);
    }

    #[test]
    fn ime_composition_in_a_buffer_bumps_revision_once() {
        // Acceptance test 3: the committed text becomes one Insert, so revision grows by 1.
        let mut buffer = Buffer::from_text("abc");
        let before = buffer.revision();
        let mut state = ImeState::Idle;
        for event in [ImeEvent::Start, ImeEvent::Input("u"), ImeEvent::Input("ü"), ImeEvent::End("ü")] {
            let (next, commit) = ime_step(state, event);
            state = next;
            if let Some(text) = commit {
                gated_apply(&mut buffer, EditCommand::Insert { at: at(0, 3), text }, false).ok();
            }
        }
        assert_eq!(buffer.revision(), before + 1);
        assert_eq!(buffer.line(0).as_deref(), Some("abcü"));
    }

    #[test]
    fn plain_input_outside_composition_commits_at_once() {
        assert_eq!(ime_step(ImeState::Idle, ImeEvent::Input("q")), (ImeState::Idle, Some("q".into())));
        assert_eq!(ime_step(ImeState::Idle, ImeEvent::Input("")), (ImeState::Idle, None));
    }

    #[test]
    fn read_only_ignores_input_and_keeps_the_revision() {
        // Acceptance test 4 (native form).
        let mut buffer = Buffer::from_text("abc");
        let before = buffer.revision();
        let cmd = EditCommand::Insert { at: at(0, 0), text: "x".into() };
        assert_eq!(gated_apply(&mut buffer, cmd, true), Ok(None));
        assert_eq!(buffer.revision(), before);
        assert_eq!(buffer.line(0).as_deref(), Some("abc"));
    }

    #[test]
    fn writable_editor_applies_the_command() {
        let mut buffer = Buffer::from_text("abc");
        let cmd = EditCommand::Insert { at: at(0, 0), text: "x".into() };
        assert!(matches!(gated_apply(&mut buffer, cmd, false), Ok(Some(_))));
        assert_eq!(buffer.revision(), 1);
    }
}
