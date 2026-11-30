//! The settings page. Its controls arrive with CV-24.

use leptos::prelude::*;

use crate::shortcut_recorder::ShortcutRecorder;
use crate::theme::ThemePicker;

/// Settings page. Hosts the theme picker and the shortcut recorder; both are empty until CV-24.
#[component]
pub fn SettingsPanel() -> impl IntoView {
    view! {
        <section class="settings" aria-label="Settings">
            <h2>"Settings"</h2>
            <ThemePicker />
            <ShortcutRecorder />
        </section>
    }
}
