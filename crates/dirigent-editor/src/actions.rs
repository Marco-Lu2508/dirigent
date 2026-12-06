//! Editor actions (D12): named commands the keymap and the palette (ENG-08) refer to by stable id.

/// An action the editor or the file finder exposes. `id()` is the stable string ENG-08 lists and the keymap stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EditorAction {
    /// Open the find bar.
    Find,
    /// Open the find-and-replace bar.
    Replace,
    /// Add a caret on the line above each caret.
    AddCursorAbove,
    /// Add a caret on the line below each caret.
    AddCursorBelow,
    /// Select the next occurrence of the current selection.
    SelectNextOccurrence,
    /// Undo the newest step.
    Undo,
    /// Redo the most recently undone step.
    Redo,
    /// Open the file finder.
    OpenFileFinder,
    /// Search file contents across the workspace.
    SearchContent,
}

const ALL: [EditorAction; 9] = [
    EditorAction::Find,
    EditorAction::Replace,
    EditorAction::AddCursorAbove,
    EditorAction::AddCursorBelow,
    EditorAction::SelectNextOccurrence,
    EditorAction::Undo,
    EditorAction::Redo,
    EditorAction::OpenFileFinder,
    EditorAction::SearchContent,
];

impl EditorAction {
    /// Every action, in a fixed order.
    #[must_use]
    pub fn all() -> &'static [EditorAction] {
        &ALL
    }

    /// Stable identifier, e.g. `"editor.find"`. Never change an existing id: keymaps store them.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Find => "editor.find",
            Self::Replace => "editor.replace",
            Self::AddCursorAbove => "editor.add_cursor_above",
            Self::AddCursorBelow => "editor.add_cursor_below",
            Self::SelectNextOccurrence => "editor.select_next_occurrence",
            Self::Undo => "editor.undo",
            Self::Redo => "editor.redo",
            Self::OpenFileFinder => "editor.open_file_finder",
            Self::SearchContent => "editor.search_content",
        }
    }
}
