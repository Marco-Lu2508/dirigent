//! Keyboard map of the editor (D12): chord bindings as data, matched against key events.
//!
//! `KeyMap` is an ordered list of `(Chord, EditorAction)`. `shortcut_recorder` (ENG-08) reads and rewrites it; this
//! module only exposes it. Default bindings use `modkey`, so Ctrl and Cmd both match them.

use dirigent_editor::actions::EditorAction;
use dirigent_types::Chord;

use crate::editor::input::KeyMods;

/// Ordered bindings. The first binding whose chord matches a key event wins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyMap {
    bindings: Vec<(Chord, EditorAction)>,
}

impl Default for KeyMap {
    fn default() -> Self {
        Self { bindings: default_bindings() }
    }
}

impl KeyMap {
    /// All bindings in order.
    #[must_use]
    pub fn bindings(&self) -> &[(Chord, EditorAction)] {
        &self.bindings
    }

    /// Binds `chord` to `action`. An existing binding for the same chord is replaced, so one chord never maps twice.
    pub fn bind(&mut self, chord: Chord, action: EditorAction) {
        match self.bindings.iter_mut().find(|(c, _)| *c == chord) {
            Some(entry) => entry.1 = action,
            None => self.bindings.push((chord, action)),
        }
    }

    /// The action bound to a key press, or `None` when no binding matches.
    #[must_use]
    pub fn action_for(&self, key: &str, mods: KeyMods) -> Option<EditorAction> {
        self.bindings.iter().find(|(chord, _)| matches(chord, key, mods)).map(|(_, action)| *action)
    }
}

/// Routes one key press through `map`. The editor calls `preventDefault` only when this returns an action.
#[must_use]
pub fn dispatch(map: &KeyMap, key: &str, mods: KeyMods) -> Option<EditorAction> {
    map.action_for(key, mods)
}

/// True when `chord` matches the key press. `modkey` accepts Ctrl or Cmd; without it Ctrl and Meta must equal the
/// chord's own flags. Shift and Alt must always equal the chord's flags, so `Mod+Z` does not fire on `Mod+Shift+Z`.
fn matches(chord: &Chord, key: &str, mods: KeyMods) -> bool {
    let command_ok = if chord.modkey {
        mods.ctrl || mods.meta
    } else {
        mods.ctrl == chord.ctrl && mods.meta == chord.meta
    };
    chord.key.eq_ignore_ascii_case(key) && chord.shift == mods.shift && chord.alt == mods.alt && command_ok
}

fn mod_chord(key: &str, shift: bool) -> Chord {
    Chord { modkey: true, shift, key: key.to_owned(), ..Chord::default() }
}

fn default_bindings() -> Vec<(Chord, EditorAction)> {
    vec![
        (mod_chord("f", false), EditorAction::Find),
        (mod_chord("h", false), EditorAction::Replace),
        (mod_chord("z", false), EditorAction::Undo),
        (mod_chord("z", true), EditorAction::Redo),
        (mod_chord("y", false), EditorAction::Redo),
        (
            Chord { modkey: true, alt: true, key: "ArrowDown".to_owned(), ..Chord::default() },
            EditorAction::AddCursorBelow,
        ),
        (mod_chord("d", false), EditorAction::SelectNextOccurrence),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    // Test helper: four flags mirror the four modifier flags of a DOM KeyboardEvent.
    #[allow(clippy::fn_params_excessive_bools)]
    fn mods(ctrl: bool, shift: bool, alt: bool, meta: bool) -> KeyMods {
        KeyMods { shift, ctrl, alt, meta }
    }

    #[test]
    fn default_map_binds_ctrl_f_to_find() {
        let map = KeyMap::default();
        assert_eq!(map.action_for("f", mods(true, false, false, false)), Some(EditorAction::Find));
    }

    #[test]
    fn every_default_action_id_is_a_known_action() {
        let map = KeyMap::default();
        for (_, action) in map.bindings() {
            assert!(EditorAction::all().contains(action), "{} is not in all()", action.id());
        }
    }

    #[test]
    fn cmd_and_ctrl_both_match_the_default_bindings() {
        let map = KeyMap::default();
        assert_eq!(map.action_for("f", mods(false, false, false, true)), Some(EditorAction::Find));
        assert_eq!(map.action_for("h", mods(false, false, false, true)), Some(EditorAction::Replace));
    }

    #[test]
    fn shift_variant_is_not_the_plain_chord() {
        let map = KeyMap::default();
        assert_eq!(map.action_for("Z", mods(true, true, false, false)), Some(EditorAction::Redo));
        assert_eq!(map.action_for("z", mods(true, false, false, false)), Some(EditorAction::Undo));
    }

    #[test]
    fn ctrl_y_redoes_and_alt_ctrl_down_adds_a_cursor_below() {
        let map = KeyMap::default();
        assert_eq!(map.action_for("y", mods(true, false, false, false)), Some(EditorAction::Redo));
        assert_eq!(
            map.action_for("ArrowDown", mods(true, false, true, false)),
            Some(EditorAction::AddCursorBelow)
        );
        assert_eq!(map.action_for("ArrowDown", mods(true, false, false, false)), None);
    }

    #[test]
    fn plain_keys_and_unbound_chords_give_no_action() {
        let map = KeyMap::default();
        assert_eq!(map.action_for("f", mods(false, false, false, false)), None);
        assert_eq!(map.action_for("q", mods(true, false, false, false)), None);
    }

    #[test]
    fn runtime_rebinding_takes_effect_without_code_change() {
        let mut map = KeyMap::default();
        map.bind(Chord { ctrl: true, key: "g".to_owned(), ..Chord::default() }, EditorAction::Find);
        assert_eq!(dispatch(&map, "g", mods(true, false, false, false)), Some(EditorAction::Find));
    }

    #[test]
    fn binding_an_existing_chord_replaces_its_action() {
        let mut map = KeyMap::default();
        map.bind(mod_chord("f", false), EditorAction::Replace);
        assert_eq!(map.action_for("f", mods(true, false, false, false)), Some(EditorAction::Replace));
        assert_eq!(map.bindings().len(), KeyMap::default().bindings().len());
    }
}
