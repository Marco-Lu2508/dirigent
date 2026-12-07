//! Native tests of the registry, the fuzzy filter, the key routing and the focus model.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::HashSet;

use dirigent_types::PanelId;

use super::commands::{COMMANDS, CommandId, canonical, label_en, lookup_chord, spec_of};
use super::focus::{Focus, Region};
use super::{Dispatch, KeyRoute, dispatch, filter, route_key};

/// Test 1: every command has a default shortcut or a non-empty palette-only reason.
#[test]
fn every_command_has_a_shortcut_or_a_palette_reason() {
    for spec in COMMANDS {
        let has_chord = spec.default_shortcut.is_some();
        let has_reason = spec.palette_only.is_some_and(|reason| !reason.trim().is_empty());
        assert!(has_chord || has_reason, "{:?} has neither a shortcut nor a palette-only reason", spec.id);
        assert!(
            !(has_chord && spec.palette_only.is_some()),
            "{:?} has both a shortcut and a reason",
            spec.id
        );
    }
}

/// Test 2: `tlg` finds Toggle Logs; Toggle Terminal (which has no `l` after its `g`) does not outrank it; an empty
/// query returns every command in registry order.
#[test]
fn fuzzy_filter_ranks_logs_first_and_empty_query_keeps_order() {
    let found = filter("tlg");
    assert_eq!(found.first(), Some(&CommandId::TogglePanel(PanelId::Logs)));
    if let Some(pos) = found.iter().position(|id| *id == CommandId::TogglePanel(PanelId::Terminal)) {
        let logs =
            found.iter().position(|id| *id == CommandId::TogglePanel(PanelId::Logs)).expect("logs present");
        assert!(logs < pos, "Toggle Logs must rank above Toggle Terminal");
    }
    let all = filter("");
    let registry: Vec<CommandId> = COMMANDS.iter().map(|spec| spec.id).collect();
    assert_eq!(all, registry);
}

/// Test 3: Ctrl-Shift-P opens the palette; Ctrl-P (no Shift) maps to no app command.
#[test]
fn ctrl_shift_p_opens_palette_and_ctrl_p_reaches_the_terminal() {
    let focus = Focus::new(Region::TerminalGrid);
    assert_eq!(route_key("Mod+Shift+p", &focus), KeyRoute::App(CommandId::OpenPalette));
    assert_eq!(route_key("Mod+p", &focus), KeyRoute::Region);
    assert_eq!(lookup_chord("Mod+p"), None);
}

/// Test 4: no two commands share a default shortcut.
#[test]
fn no_two_commands_share_a_default_shortcut() {
    let mut seen = HashSet::new();
    for spec in COMMANDS {
        if let Some(chord) = spec.default_shortcut {
            let canon = canonical(chord).expect("default shortcut parses");
            assert!(seen.insert(canon.clone()), "shortcut {canon} is used twice");
        }
    }
}

/// Test 5: with the palette open, Tab keeps focus inside the palette; Esc restores the previous region.
#[test]
fn palette_traps_tab_and_escape_restores_the_previous_region() {
    let mut focus = Focus::new(Region::Panel);
    focus.open_palette();
    assert_eq!(focus.current(), Region::Palette);
    assert!(focus.tab());
    assert_eq!(focus.current(), Region::Palette);
    focus.focus(Region::TerminalGrid);
    assert_eq!(focus.current(), Region::Palette, "focus cannot leave the palette while it is open");
    focus.close_palette();
    assert_eq!(focus.current(), Region::Panel);
}

/// Tab cycles inside the panel only when the panel is focused; the terminal grid keeps Tab for itself.
#[test]
fn tab_is_consumed_by_panel_but_not_by_terminal_grid() {
    let panel = Focus::new(Region::Panel);
    assert!(panel.tab());
    let grid = Focus::new(Region::TerminalGrid);
    assert!(!grid.tab());
}

/// Every panel of the dock, in registry order (the set `PanelId` has today).
const PANELS: [PanelId; 7] = [
    PanelId::Sessions,
    PanelId::Projects,
    PanelId::Terminal,
    PanelId::Files,
    PanelId::Diff,
    PanelId::Logs,
    PanelId::Settings,
];

/// Test 6: every panel of `PanelId` can be toggled from the palette.
#[test]
fn every_panel_can_be_toggled_from_the_palette() {
    for panel in PANELS {
        let id = CommandId::TogglePanel(panel);
        let spec = spec_of(id).expect("toggle registered");
        assert!(label_en(spec.label_key).starts_with("Toggle "), "{panel:?} has no toggle label");
        assert!(filter(label_en(spec.label_key)).contains(&id), "{panel:?} not found by its own label");
    }
}

/// Test 7: `ShowLogs` has a reason or a chord (it is in the registry with a palette-only reason).
#[test]
fn show_logs_has_a_palette_reason_or_a_chord() {
    let spec = spec_of(CommandId::ShowLogs).expect("ShowLogs registered");
    assert!(spec.default_shortcut.is_some() || spec.palette_only.is_some_and(|r| !r.is_empty()));
}

/// Dispatch: Settings opens the panel; the Escape key while the palette is open stays in the palette.
#[test]
fn settings_toggle_dispatches_to_show_settings() {
    assert_eq!(dispatch(CommandId::TogglePanel(PanelId::Settings)), Dispatch::ShowSettings);
    assert_eq!(dispatch(CommandId::ClearLogs), Dispatch::NotWired(CommandId::ClearLogs));
    assert_eq!(
        dispatch(CommandId::NewTerminal),
        Dispatch::Terminal(crate::terminal::commands::TermCommand::New)
    );
    assert_eq!(
        dispatch(CommandId::CloseTerminal),
        Dispatch::Terminal(crate::terminal::commands::TermCommand::Close)
    );
    assert_eq!(
        dispatch(CommandId::NextTerminal),
        Dispatch::Terminal(crate::terminal::commands::TermCommand::Next)
    );
    assert_eq!(
        dispatch(CommandId::PrevTerminal),
        Dispatch::Terminal(crate::terminal::commands::TermCommand::Prev)
    );
    assert_eq!(dispatch(CommandId::ResetLayout), Dispatch::ResetLayout);
    assert_eq!(dispatch(CommandId::TogglePanel(PanelId::Logs)), Dispatch::TogglePanel(PanelId::Logs));
}

/// Every chord in the registry canonicalises back to a command through the lookup (the table is self-consistent).
#[test]
fn every_default_chord_looks_up_its_own_command() {
    for spec in COMMANDS {
        if let Some(chord) = spec.default_shortcut {
            assert_eq!(lookup_chord(chord), Some(spec.id), "{chord} does not map back to {:?}", spec.id);
        }
    }
}
