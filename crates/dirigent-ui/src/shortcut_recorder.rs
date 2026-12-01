//! Keyboard shortcut recorder for the settings page.
//!
//! The pure parts (`chord_from_event`, `on_key`) are native-testable. The component records one key press,
//! checks the candidate with `ShortcutSettings::validate` before sending, and cancels on Escape or blur.

use dirigent_types::{Chord, ShortcutSettings};
use leptos::ev::KeyboardEvent;
use leptos::prelude::*;
use serde_json::json;

use crate::act_settings::{self, SettingErrors};
use crate::app::Ctx;
use crate::panel_settings::patch_for;

/// One key press as the browser reports it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)]
pub struct KeyPress {
    /// `KeyboardEvent.key`, for example `Enter`, `a` or `F5`.
    pub key: String,
    /// Control held.
    pub ctrl: bool,
    /// Alt (Option) held.
    pub alt: bool,
    /// Shift held.
    pub shift: bool,
    /// Meta (Cmd or the Windows key) held.
    pub meta: bool,
}

/// What a key press means while recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Escape without modifiers: stop recording, change nothing.
    Cancel,
    /// A modifier on its own: keep recording.
    Ignore,
    /// The chord is refused; the message says why.
    Reject(String),
    /// The chord in canonical spelling, ready to send.
    Accept(String),
}

/// Recorder state shown to the user.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum RecorderState {
    /// Not recording; the button shows the current chord.
    #[default]
    Idle,
    /// Waiting for a key press.
    Recording,
    /// Recording, after a refused chord; holds the reason.
    Conflict(String),
}

/// Builds the canonical chord for a key press, or `None` for a modifier on its own or a key the grammar lacks.
///
/// On macOS `Meta` is the platform modifier (`Mod`); elsewhere `Ctrl` is. The other one stays a plain modifier.
#[must_use]
pub fn chord_from_event(press: &KeyPress, mac: bool) -> Option<String> {
    if matches!(press.key.as_str(), "Shift" | "Control" | "Alt" | "Meta" | "OS" | "AltGraph" | "Dead" | "") {
        return None;
    }
    let key = if press.key == " " { "Space" } else { press.key.as_str() };
    let (modkey, ctrl, meta) =
        if mac { (press.meta, press.ctrl, false) } else { (press.ctrl, false, press.meta) };
    let mut parts: Vec<&str> = Vec::new();
    if modkey {
        parts.push("Mod");
    }
    if ctrl {
        parts.push("Ctrl");
    }
    if press.alt {
        parts.push("Alt");
    }
    if press.shift {
        parts.push("Shift");
    }
    if meta {
        parts.push("Meta");
    }
    parts.push(key);
    Chord::parse(&parts.join("+")).ok().map(|chord| chord.canonical())
}

/// Decides what a key press does for `action` (`send`, `newline`, `queue`, `steer` or `cancel`). Escape
/// without modifiers cancels; any other chord is checked against the whole shortcut set before it is accepted.
#[must_use]
pub fn on_key(shortcuts: &ShortcutSettings, action: &str, press: &KeyPress, mac: bool) -> Outcome {
    let bare = !(press.ctrl || press.alt || press.shift || press.meta);
    if bare && press.key == "Escape" {
        return Outcome::Cancel;
    }
    let Some(chord) = chord_from_event(press, mac) else {
        return Outcome::Ignore;
    };
    let mut candidate = shortcuts.clone();
    let slot = match action {
        "send" => &mut candidate.send,
        "newline" => &mut candidate.newline,
        "queue" => &mut candidate.queue,
        "steer" => &mut candidate.steer,
        "cancel" => &mut candidate.cancel,
        other => return Outcome::Reject(format!("unknown shortcut action: {other}")),
    };
    slot.clone_from(&chord);
    match candidate.validate() {
        Ok(()) => Outcome::Accept(chord),
        Err(error) => Outcome::Reject(error.to_string()),
    }
}

/// Whether the browser reports a Mac, which decides the `Mod` modifier.
fn running_on_mac() -> bool {
    leptos::prelude::window().navigator().platform().unwrap_or_default().contains("Mac")
}

fn press_from(ev: &KeyboardEvent) -> KeyPress {
    KeyPress {
        key: ev.key(),
        ctrl: ev.ctrl_key(),
        alt: ev.alt_key(),
        shift: ev.shift_key(),
        meta: ev.meta_key(),
    }
}

/// Recorder for one shortcut. The button names the action and shows the current chord; while recording, the
/// next non-modifier key press becomes the chord.
#[component]
pub fn ShortcutRecorder(
    /// Shared app context.
    ctx: Ctx,
    /// Settings errors slot.
    errors: SettingErrors,
    /// Shortcut key in the settings document, for example `send`.
    action: &'static str,
    /// Visible label, for example `Send`.
    label: &'static str,
    /// Reads the current chord from the settings document.
    current: fn(&ShortcutSettings) -> String,
) -> impl IntoView {
    let state = RwSignal::new(RecorderState::Idle);
    let path = format!("shortcuts.{action}");
    let err_path = path.clone();
    let on_keydown = move |ev: KeyboardEvent| {
        if state.get_untracked() == RecorderState::Idle {
            return;
        }
        ev.prevent_default();
        ev.stop_propagation();
        let press = press_from(&ev);
        let outcome =
            ctx.state.with_untracked(|s| on_key(&s.settings.shortcuts, action, &press, running_on_mac()));
        match outcome {
            Outcome::Cancel => state.set(RecorderState::Idle),
            Outcome::Ignore => {}
            Outcome::Reject(message) => state.set(RecorderState::Conflict(message)),
            Outcome::Accept(chord) => {
                state.set(RecorderState::Idle);
                act_settings::update(
                    ctx,
                    errors,
                    path.clone(),
                    patch_for(&["shortcuts", action], json!(chord)),
                );
            }
        }
    };
    let status = move || match state.get() {
        RecorderState::Idle => String::new(),
        RecorderState::Recording => "Press the new shortcut. Escape cancels.".to_owned(),
        RecorderState::Conflict(message) => format!("{message}. Press another shortcut or Escape to cancel."),
    };
    view! {
        <div class="shortcut-recorder">
            <span class="shortcut-label">{label}</span>
            <button
                type="button"
                class="shortcut-button"
                aria-label=format!("{label} shortcut. Activate to change.")
                aria-describedby=format!("{action}-status")
                on:click=move |_| state.set(RecorderState::Recording)
                on:keydown=on_keydown
                on:blur=move |_| state.set(RecorderState::Idle)
            >
                {move || ctx.state.with(|s| current(&s.settings.shortcuts))}
            </button>
            <span id=format!("{action}-status") role="status" class="shortcut-status">{status}</span>
            {move || act_settings::error_for(errors, &err_path).map(|message| view! {
                <span role="alert" class="field-error">{message}</span>
            })}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use dirigent_types::ShortcutSettings;

    use super::{KeyPress, Outcome, chord_from_event, on_key};

    fn press(key: &str) -> KeyPress {
        KeyPress { key: key.to_owned(), ..KeyPress::default() }
    }

    #[test]
    fn chord_table_canonicalises_each_platform_modifier() {
        let ctrl_enter = KeyPress { ctrl: true, ..press("Enter") };
        assert_eq!(chord_from_event(&ctrl_enter, false).as_deref(), Some("Mod+Enter"));
        let cmd_enter = KeyPress { meta: true, ..press("Enter") };
        assert_eq!(chord_from_event(&cmd_enter, true).as_deref(), Some("Mod+Enter"));
        let ctrl_on_mac = KeyPress { ctrl: true, ..press("Enter") };
        assert_eq!(chord_from_event(&ctrl_on_mac, true).as_deref(), Some("Ctrl+Enter"));
        let shift_enter = KeyPress { shift: true, ..press("Enter") };
        assert_eq!(chord_from_event(&shift_enter, false).as_deref(), Some("Shift+Enter"));
        assert_eq!(chord_from_event(&press(" "), false).as_deref(), Some("Space"));
        assert_eq!(chord_from_event(&press("F5"), false).as_deref(), Some("F5"));
    }

    #[test]
    fn a_modifier_alone_or_an_unknown_key_is_not_a_chord() {
        assert_eq!(chord_from_event(&press("Shift"), false), None);
        assert_eq!(chord_from_event(&press("Control"), true), None);
        assert_eq!(chord_from_event(&press("Dead"), false), None);
        assert_eq!(chord_from_event(&press(""), false), None);
    }

    #[test]
    fn bare_escape_cancels_and_a_modifier_keeps_recording() {
        let shortcuts = ShortcutSettings::default();
        assert_eq!(on_key(&shortcuts, "send", &press("Escape"), false), Outcome::Cancel);
        assert_eq!(on_key(&shortcuts, "send", &press("Shift"), false), Outcome::Ignore);
    }

    #[test]
    fn a_free_chord_is_accepted_in_canonical_form() {
        let shortcuts = ShortcutSettings::default();
        let chord = KeyPress { alt: true, ..press("k") };
        assert_eq!(on_key(&shortcuts, "steer", &chord, false), Outcome::Accept("Alt+k".to_owned()));
    }

    #[test]
    fn a_chord_that_collides_is_rejected_and_names_both_actions() {
        // Enter already sends; binding it to newline would make send and newline collide.
        let shortcuts = ShortcutSettings::default();
        match on_key(&shortcuts, "newline", &press("Enter"), false) {
            Outcome::Reject(message) => assert!(message.contains("send") && message.contains("newline")),
            other => panic!("expected a conflict, got {other:?}"),
        }
    }

    #[test]
    fn an_unknown_action_is_rejected_not_panicked() {
        let shortcuts = ShortcutSettings::default();
        assert!(matches!(on_key(&shortcuts, "bogus", &press("k"), false), Outcome::Reject(_)));
    }
}
