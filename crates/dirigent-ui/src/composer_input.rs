//! The prompt textarea and the key model behind the composer shortcuts.
//!
//! The textarea turns each DOM key event into a [`KeyInfo`] and hands it to the composer, which decides what the
//! key means. [`chord_matches`] is pure so the shortcut table can be tested natively.

use dirigent_types::Chord;
use leptos::ev::KeyboardEvent;
use leptos::prelude::*;

/// One key press, reduced to what the shortcut logic needs.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct KeyInfo {
    /// The key name as the browser reports it: `Enter`, `Escape`, `a`.
    pub key: String,
    /// Control is held.
    pub ctrl: bool,
    /// Alt (Option) is held.
    pub alt: bool,
    /// Shift is held.
    pub shift: bool,
    /// Meta (Cmd, Windows key) is held.
    pub meta: bool,
    /// An input method is composing text; the key belongs to the IME.
    pub composing: bool,
}

/// True when `chord` is pressed: the key name matches (ignoring letter case) and every modifier matches exactly.
/// `Mod` means Meta on macOS and Control elsewhere.
#[must_use]
pub fn chord_matches(chord: &Chord, key: &KeyInfo, mac: bool) -> bool {
    let want_ctrl = chord.ctrl || (chord.modkey && !mac);
    let want_meta = chord.meta || (chord.modkey && mac);
    chord.key.eq_ignore_ascii_case(&key.key)
        && want_ctrl == key.ctrl
        && want_meta == key.meta
        && chord.alt == key.alt
        && chord.shift == key.shift
}

/// True on macOS, judged from the user agent. Browser-only; false when no window exists.
#[must_use]
pub fn is_mac() -> bool {
    web_sys::window()
        .and_then(|window| window.navigator().user_agent().ok())
        .is_some_and(|agent| agent.contains("Macintosh"))
}

/// Prompt textarea. Every key goes to `on_key`, which returns true when the key was used; the browser's default
/// for that key (a newline for Enter) is then suppressed.
#[component]
pub fn ComposerInput(text: RwSignal<String>, on_key: Callback<KeyInfo, bool>) -> impl IntoView {
    let on_keydown = move |ev: KeyboardEvent| {
        let info = KeyInfo {
            key: ev.key(),
            ctrl: ev.ctrl_key(),
            alt: ev.alt_key(),
            shift: ev.shift_key(),
            meta: ev.meta_key(),
            composing: ev.is_composing(),
        };
        if on_key.run(info) {
            ev.prevent_default();
        }
    };
    view! {
        <label for="prompt" class="sr-only">"Message"</label>
        <textarea
            id="prompt"
            rows="2"
            placeholder="Message Dirigent…"
            aria-describedby="composer-hint"
            prop:value=move || text.get()
            on:input=move |ev| text.set(event_target_value(&ev))
            on:keydown=on_keydown
        ></textarea>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: &str) -> KeyInfo {
        KeyInfo { key: name.into(), ctrl: false, alt: false, shift: false, meta: false, composing: false }
    }

    fn chord(text: &str) -> Chord {
        Chord::parse(text).expect("test chord parses")
    }

    #[test]
    fn mod_enter_is_meta_on_mac_and_ctrl_elsewhere() {
        let mod_enter = chord("Mod+Enter");
        let meta_press = KeyInfo { meta: true, ..key("Enter") };
        let ctrl_press = KeyInfo { ctrl: true, ..key("Enter") };
        assert!(chord_matches(&mod_enter, &meta_press, true));
        assert!(!chord_matches(&mod_enter, &ctrl_press, true));
        assert!(chord_matches(&mod_enter, &ctrl_press, false));
        assert!(!chord_matches(&mod_enter, &meta_press, false));
    }

    #[test]
    fn shift_enter_does_not_match_plain_enter_and_extra_modifiers_do_not_match() {
        let shift_enter = chord("Shift+Enter");
        let shift_press = KeyInfo { shift: true, ..key("Enter") };
        assert!(chord_matches(&shift_enter, &shift_press, false));
        assert!(!chord_matches(&shift_enter, &key("Enter"), false));
        assert!(!chord_matches(&chord("Enter"), &shift_press, false));
        assert!(!chord_matches(&chord("Enter"), &KeyInfo { alt: true, ..key("Enter") }, false));
        assert!(!chord_matches(
            &chord("Mod+Enter"),
            &KeyInfo { ctrl: true, shift: true, ..key("Enter") },
            false
        ));
        assert!(!chord_matches(&chord("Escape"), &key("Enter"), false));
    }

    #[test]
    fn letter_keys_ignore_case() {
        assert!(chord_matches(&chord("Mod+k"), &KeyInfo { ctrl: true, ..key("K") }, false));
    }
}
