//! The command registry: one table of every action the palette, the shortcuts and the panel toggles share.
//!
//! Each entry names its label key, its default chord and, when it has no chord, the reason it is palette-only.
//! The table is pure data; `lookup_chord` maps a canonical chord string to a command for the root key listener.

use dirigent_types::{Chord, PanelId};

/// Every action a user can run from the palette or a shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandId {
    /// Opens the command palette.
    OpenPalette,
    /// Shows or hides one dock panel.
    TogglePanel(PanelId),
    /// Starts a new terminal tab.
    NewTerminal,
    /// Closes the focused terminal tab.
    CloseTerminal,
    /// Focuses the next terminal tab.
    NextTerminal,
    /// Focuses the previous terminal tab.
    PrevTerminal,
    /// Moves the focus to the splitter between two panes.
    FocusSplitter,
    /// Splits the focused pane side by side.
    SplitVertical,
    /// Splits the focused pane stacked.
    SplitHorizontal,
    /// Closes the focused pane.
    ClosePane,
    /// Opens the log viewer.
    ShowLogs,
    /// Clears the log viewer.
    ClearLogs,
    /// Restores the default dock layout.
    ResetLayout,
}

/// One registry entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandSpec {
    /// The command this entry runs.
    pub id: CommandId,
    /// The i18n key of the label.
    pub label_key: &'static str,
    /// The default chord, in the grammar of `Chord::parse`; `None` when the command has no chord.
    pub default_shortcut: Option<&'static str>,
    /// Why the command has no chord. Required (non-empty) when `default_shortcut` is `None`.
    pub palette_only: Option<&'static str>,
}

/// The full registry. Order is the order the palette lists commands when the query is empty.
pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: CommandId::OpenPalette,
        label_key: "palette.open",
        default_shortcut: Some("Mod+Shift+P"),
        palette_only: None,
    },
    CommandSpec {
        id: CommandId::TogglePanel(PanelId::Sessions),
        label_key: "palette.toggle_sessions",
        default_shortcut: Some("Mod+Shift+E"),
        palette_only: None,
    },
    CommandSpec {
        id: CommandId::TogglePanel(PanelId::Projects),
        label_key: "palette.toggle_projects",
        default_shortcut: Some("Mod+Shift+J"),
        palette_only: None,
    },
    CommandSpec {
        id: CommandId::TogglePanel(PanelId::Terminal),
        label_key: "palette.toggle_terminal",
        default_shortcut: Some("Mod+Shift+T"),
        palette_only: None,
    },
    CommandSpec {
        id: CommandId::TogglePanel(PanelId::Files),
        label_key: "palette.toggle_files",
        default_shortcut: Some("Mod+Shift+I"),
        palette_only: None,
    },
    CommandSpec {
        id: CommandId::TogglePanel(PanelId::Diff),
        label_key: "palette.toggle_diff",
        default_shortcut: Some("Mod+Shift+D"),
        palette_only: None,
    },
    CommandSpec {
        id: CommandId::TogglePanel(PanelId::Logs),
        label_key: "palette.toggle_logs",
        default_shortcut: Some("Mod+Shift+L"),
        palette_only: None,
    },
    CommandSpec {
        id: CommandId::TogglePanel(PanelId::Settings),
        label_key: "palette.toggle_settings",
        default_shortcut: Some("Mod+Shift+,"),
        palette_only: None,
    },
    CommandSpec {
        id: CommandId::NewTerminal,
        label_key: "palette.new_terminal",
        default_shortcut: Some("Mod+Shift+N"),
        palette_only: None,
    },
    CommandSpec {
        id: CommandId::CloseTerminal,
        label_key: "palette.close_terminal",
        default_shortcut: Some("Mod+Shift+W"),
        palette_only: None,
    },
    CommandSpec {
        id: CommandId::NextTerminal,
        label_key: "palette.next_terminal",
        default_shortcut: Some("Mod+Shift+ArrowRight"),
        palette_only: None,
    },
    CommandSpec {
        id: CommandId::PrevTerminal,
        label_key: "palette.prev_terminal",
        default_shortcut: Some("Mod+Shift+ArrowLeft"),
        palette_only: None,
    },
    CommandSpec {
        id: CommandId::FocusSplitter,
        label_key: "palette.focus_splitter",
        default_shortcut: None,
        palette_only: Some("rare action; reached from the palette to keep the chord table small"),
    },
    CommandSpec {
        id: CommandId::SplitVertical,
        label_key: "palette.split_vertical",
        default_shortcut: None,
        palette_only: Some("layout edit; infrequent, so no chord is spent on it"),
    },
    CommandSpec {
        id: CommandId::SplitHorizontal,
        label_key: "palette.split_horizontal",
        default_shortcut: None,
        palette_only: Some("layout edit; infrequent, so no chord is spent on it"),
    },
    CommandSpec {
        id: CommandId::ClosePane,
        label_key: "palette.close_pane",
        default_shortcut: None,
        palette_only: Some("layout edit; infrequent, so no chord is spent on it"),
    },
    CommandSpec {
        id: CommandId::ShowLogs,
        label_key: "palette.show_logs",
        default_shortcut: None,
        palette_only: Some("same panel as the Logs toggle, which already has a chord"),
    },
    CommandSpec {
        id: CommandId::ClearLogs,
        label_key: "palette.clear_logs",
        default_shortcut: None,
        palette_only: Some("destructive; kept out of the chord table on purpose"),
    },
    CommandSpec {
        id: CommandId::ResetLayout,
        label_key: "palette.reset_layout",
        default_shortcut: None,
        palette_only: Some("destructive; kept out of the chord table on purpose"),
    },
];

/// English text for a label key. The palette shows this; the i18n catalogue can replace it later.
#[must_use]
pub fn label_en(key: &str) -> &'static str {
    match key {
        "palette.open" => "Open Command Palette",
        "palette.toggle_sessions" => "Toggle Sessions",
        "palette.toggle_projects" => "Toggle Projects",
        "palette.toggle_terminal" => "Toggle Terminal",
        "palette.toggle_files" => "Toggle Files",
        "palette.toggle_diff" => "Toggle Diff",
        "palette.toggle_logs" => "Toggle Logs",
        "palette.toggle_settings" => "Toggle Settings",
        "palette.new_terminal" => "New Terminal",
        "palette.close_terminal" => "Close Terminal",
        "palette.next_terminal" => "Next Terminal",
        "palette.prev_terminal" => "Previous Terminal",
        "palette.focus_splitter" => "Focus Splitter",
        "palette.split_vertical" => "Split Vertical",
        "palette.split_horizontal" => "Split Horizontal",
        "palette.close_pane" => "Close Pane",
        "palette.show_logs" => "Show Logs",
        "palette.clear_logs" => "Clear Logs",
        "palette.reset_layout" => "Reset Layout",
        _ => "Unknown Command",
    }
}

/// Finds the registry entry of a command.
#[must_use]
pub fn spec_of(id: CommandId) -> Option<&'static CommandSpec> {
    COMMANDS.iter().find(|spec| spec.id == id)
}

/// Canonical spelling of a chord, or `None` when it does not parse.
#[must_use]
pub fn canonical(chord: &str) -> Option<String> {
    Chord::parse(chord).ok().map(|parsed| parsed.canonical())
}

/// The command whose default chord is `chord` (given in any spelling the grammar accepts).
#[must_use]
pub fn lookup_chord(chord: &str) -> Option<CommandId> {
    let wanted = canonical(chord)?;
    COMMANDS
        .iter()
        .find(|spec| spec.default_shortcut.and_then(canonical).as_deref() == Some(wanted.as_str()))
        .map(|spec| spec.id)
}
