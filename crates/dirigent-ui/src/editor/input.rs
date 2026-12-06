//! Input handling of the editor view: the textarea-value diff, the IME composition reducer and the read-only gate.
//! Pure functions, unit-tested natively. The DOM glue in `view.rs` only forwards events here.

use dirigent_editor::buffer::{Buffer, Changed};
use dirigent_editor::cursor::{CursorSet, Selection};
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

/// Caret position after `cmd` has been applied: after inserted text, or at the start of a removed span.
#[must_use]
pub fn caret_after(cmd: &EditCommand) -> Position {
    match cmd {
        EditCommand::Insert { at, text } => edit::end_of(*at, text),
        EditCommand::Delete { range } => range.start,
        EditCommand::Replace { range, text } => edit::end_of(range.start, text),
    }
}

/// Spaces inserted by Tab. The spec does not fix the width; four spaces is the common default.
pub const INDENT: &str = "    ";

/// Modifier keys of a keydown event. The four flags are the browser's own modifier set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // Mirrors the four modifier flags of a DOM KeyboardEvent.
pub struct KeyMods {
    /// Shift is held.
    pub shift: bool,
    /// Ctrl is held.
    pub ctrl: bool,
    /// Alt is held.
    pub alt: bool,
    /// Meta (Cmd) is held.
    pub meta: bool,
}

impl KeyMods {
    /// True when no modifier other than Shift is held. Shift alone does not turn a key into a shortcut.
    #[must_use]
    pub fn plain(self) -> bool {
        !(self.ctrl || self.alt || self.meta)
    }
}

/// Edits for one key press, one per selection, in descending order of start position. Applying them in this order
/// keeps the positions of the earlier entries valid. Returns an empty list for keys the editor does not handle; the
/// caller must then not call `preventDefault`.
///
/// Handled keys: `Backspace`, `Delete`, `Enter` (line ending of the buffer), `Tab` (`INDENT`). A non-empty selection
/// is replaced or deleted; a caret deletes one char before (Backspace) or after (Delete) it, which joins lines at a
/// line edge.
#[must_use]
pub fn key_to_edits(key: &str, mods: KeyMods, cursors: &CursorSet, buffer: &Buffer) -> Vec<EditCommand> {
    if !mods.plain() {
        return Vec::new();
    }
    // Selections are sorted by start; the reversed list applies the last one first.
    let mut out: Vec<EditCommand> =
        cursors.selections().iter().filter_map(|sel| edit_for(key, *sel, buffer)).collect();
    out.reverse();
    out
}

/// The single command of `key_to_edits` for the primary (first) selection. Multi-cursor callers must use
/// `key_to_edits`; this form exists for the one-caret case.
#[must_use]
pub fn key_to_edit(key: &str, mods: KeyMods, cursors: &CursorSet, buffer: &Buffer) -> Option<EditCommand> {
    key_to_edits(key, mods, cursors, buffer).into_iter().last()
}

fn edit_for(key: &str, sel: Selection, buffer: &Buffer) -> Option<EditCommand> {
    match key {
        "Backspace" => {
            if !sel.is_caret() {
                return Some(EditCommand::Delete { range: sel.start()..sel.end() });
            }
            let at = sel.head;
            let before = before_caret(at, buffer)?;
            Some(EditCommand::Delete { range: before..at })
        }
        "Delete" => {
            if !sel.is_caret() {
                return Some(EditCommand::Delete { range: sel.start()..sel.end() });
            }
            let at = sel.head;
            let after = after_caret(at, buffer)?;
            Some(EditCommand::Delete { range: at..after })
        }
        "Enter" => Some(text_at(sel, line_break(buffer))),
        "Tab" => Some(text_at(sel, INDENT.to_owned())),
        _ => None,
    }
}

/// Insert of `text` at a caret, or replacement of a selection with `text`.
fn text_at(sel: Selection, text: String) -> EditCommand {
    if sel.is_caret() {
        EditCommand::Insert { at: sel.head, text }
    } else {
        EditCommand::Replace { range: sel.start()..sel.end(), text }
    }
}

/// Position one char before `at`, or the end of the previous line when `at` is at column 0. `None` at the start of
/// the buffer. The line break joined by that step is the one the buffer stores (`\r\n` counts as one break).
fn before_caret(at: Position, buffer: &Buffer) -> Option<Position> {
    if at.col > 0 {
        return Some(Position { line: at.line, col: at.col - 1 });
    }
    let prev = at.line.checked_sub(1)?;
    let len = buffer.line(prev)?.chars().count();
    Some(Position { line: prev, col: u32::try_from(len).ok()? })
}

/// Position one char after `at`, or the start of the next line at the end of a line. `None` at the end of the
/// buffer.
fn after_caret(at: Position, buffer: &Buffer) -> Option<Position> {
    let len = buffer.line(at.line)?.chars().count();
    if usize::try_from(at.col).ok()? < len {
        return Some(Position { line: at.line, col: at.col + 1 });
    }
    (at.line + 1 < buffer.len_lines()).then_some(Position { line: at.line + 1, col: 0 })
}

/// The buffer's line ending as text: `\r\n` for a CRLF file, `\n` otherwise.
fn line_break(buffer: &Buffer) -> String {
    match buffer.line_ending() {
        dirigent_types::editor::LineEnding::Crlf => "\r\n".to_owned(),
        dirigent_types::editor::LineEnding::Lf => "\n".to_owned(),
    }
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

#[cfg(test)]
mod key_tests {
    use super::*;
    use dirigent_editor::cursor::Selection;
    use dirigent_types::editor::LineEnding;

    fn at(line: u32, col: u32) -> Position {
        Position { line, col }
    }

    fn caret(line: u32, col: u32) -> CursorSet {
        CursorSet::with_caret(at(line, col))
    }

    fn none() -> KeyMods {
        KeyMods::default()
    }

    /// Applies the key edits to a buffer, as the component does.
    fn press(text: &str, cursors: &CursorSet, key: &str) -> (String, u64) {
        let mut buffer = Buffer::from_text(text);
        for cmd in key_to_edits(key, none(), cursors, &buffer) {
            buffer.apply(cmd).expect("valid key edit");
        }
        (buffer.to_text_body(), buffer.revision())
    }

    #[test]
    fn backspace_deletes_the_char_before_the_caret() {
        assert_eq!(press("abc", &caret(0, 2), "Backspace").0, "ac");
    }

    #[test]
    fn backspace_at_column_0_joins_the_lines() {
        // Acceptance break: the join test below fails if this branch returns no command.
        assert_eq!(press("ab\ncd", &caret(1, 0), "Backspace").0, "abcd");
    }

    #[test]
    fn backspace_on_the_crlf_buffer_removes_the_whole_break() {
        // CRLF: the join removes both characters of the terminator, never a lone "\r".
        let (text, _) = press("ab\r\ncd", &caret(1, 0), "Backspace");
        assert_eq!(text, "abcd");
    }

    #[test]
    fn backspace_at_the_start_of_the_buffer_is_a_no_op() {
        assert_eq!(key_to_edits("Backspace", none(), &caret(0, 0), &Buffer::from_text("ab")), vec![]);
    }

    #[test]
    fn backspace_removes_one_emoji_not_one_byte() {
        // The emoji is four bytes and one char.
        assert_eq!(press("a😀b", &caret(0, 2), "Backspace").0, "ab");
    }

    #[test]
    fn backspace_removes_a_base_char_and_keeps_its_combining_mark_as_a_separate_char() {
        // "e" + U+0301 is two chars: one Backspace after the mark removes only the mark.
        assert_eq!(press("e\u{301}x", &caret(0, 2), "Backspace").0, "ex");
    }

    #[test]
    fn delete_removes_the_char_after_the_caret() {
        assert_eq!(press("abc", &caret(0, 1), "Delete").0, "ac");
    }

    #[test]
    fn delete_at_line_end_joins_the_next_line() {
        assert_eq!(press("ab\ncd", &caret(0, 2), "Delete").0, "abcd");
    }

    #[test]
    fn delete_at_the_end_of_the_buffer_is_a_no_op() {
        assert_eq!(key_to_edits("Delete", none(), &caret(1, 2), &Buffer::from_text("ab\ncd")), vec![]);
    }

    #[test]
    fn selection_is_deleted_whole_by_backspace_and_delete() {
        let sel = CursorSet::from_selections(vec![Selection { anchor: at(0, 1), head: at(0, 3) }]);
        assert_eq!(press("abcd", &sel, "Backspace").0, "ad");
        assert_eq!(press("abcd", &sel, "Delete").0, "ad");
    }

    #[test]
    fn enter_uses_the_buffer_line_ending() {
        assert_eq!(press("ab", &caret(0, 1), "Enter").0, "a\nb");
        let crlf = Buffer::from_text("ab\r\ncd");
        assert_eq!(crlf.line_ending(), LineEnding::Crlf);
        let cmds = key_to_edits("Enter", none(), &caret(0, 1), &crlf);
        assert_eq!(cmds, vec![EditCommand::Insert { at: at(0, 1), text: "\r\n".into() }]);
    }

    #[test]
    fn tab_inserts_the_indent() {
        assert_eq!(press("ab", &caret(0, 0), "Tab").0, "    ab");
    }

    #[test]
    fn read_only_and_modified_keys_are_not_edits_here() {
        // Modified keys (Ctrl+Backspace) are shortcuts, not edits; the caller leaves them to the browser.
        let ctrl = KeyMods { ctrl: true, ..KeyMods::default() };
        assert_eq!(key_to_edits("Backspace", ctrl, &caret(0, 1), &Buffer::from_text("ab")), vec![]);
        assert_eq!(key_to_edits("a", none(), &caret(0, 1), &Buffer::from_text("ab")), vec![]);
    }

    #[test]
    fn two_carets_are_both_edited_in_one_key_press() {
        // Multi-cursor: carets at (0,1) and (1,1) in "ab\ncd" both delete one char before them.
        let set = CursorSet::from_selections(vec![Selection::caret(at(0, 1)), Selection::caret(at(1, 1))]);
        assert_eq!(press("ab\ncd", &set, "Backspace").0, "b\nd");
    }

    #[test]
    fn key_to_edit_gives_the_primary_command_for_one_caret() {
        let buffer = Buffer::from_text("abc");
        assert_eq!(
            key_to_edit("Backspace", none(), &caret(0, 2), &buffer),
            Some(EditCommand::Delete { range: at(0, 1)..at(0, 2) })
        );
        assert_eq!(key_to_edit("Escape", none(), &caret(0, 2), &buffer), None);
    }
}

#[cfg(test)]
mod caret_after_tests {
    use super::*;

    #[test]
    fn caret_moves_to_the_end_of_inserted_text_or_the_start_of_a_removed_span() {
        let at = Position { line: 0, col: 1 };
        assert_eq!(caret_after(&EditCommand::Insert { at, text: "xy".into() }), Position { line: 0, col: 3 });
        assert_eq!(caret_after(&EditCommand::Delete { range: at..Position { line: 0, col: 3 } }), at);
        assert_eq!(
            caret_after(&EditCommand::Replace { range: at..Position { line: 0, col: 3 }, text: "\n".into() }),
            Position { line: 1, col: 0 }
        );
    }
}
