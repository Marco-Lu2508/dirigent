//! The Terminal section of the settings page (TERM17): shell, scrollback and idle minutes. Out-of-range numbers are
//! refused on the page as form errors through `act_settings::error_for`. The shell is always sent: the server is the
//! authority, and its 400 is shown next to the field. The client-side shell check is a hint only.

use dirigent_types::Settings;
use leptos::ev::Event;
use leptos::prelude::*;
use serde_json::Value;

use super::terminal::{IDLE_RANGE, SCROLLBACK_RANGE, fields, range_error, shell_warning};
use crate::act_settings::{self, SettingError, SettingErrors};
use crate::app::Ctx;
use crate::panel_settings::{field_error, patch_for};

/// Parses a number field; text that is not a whole number gives `None`.
fn parse_number(raw: &str) -> Option<u32> {
    raw.trim().parse::<u32>().ok()
}

/// The stored shell, scrollback and idle minutes of the document `settings`.
fn stored(settings: &Settings) -> (String, u32, u32) {
    fields(settings)
}

/// The terminal section. Each control sends its own merge patch through `act_settings::update`.
#[component]
pub fn TerminalPane(ctx: Ctx) -> impl IntoView {
    let errors: SettingErrors = RwSignal::new(None);
    let values = move || ctx.state.with(|s| stored(&s.settings));
    let shell = move || values().0;
    let scrollback = move || values().1;
    let idle = move || values().2;
    let hint = move || shell_warning(&shell()).unwrap_or_default();

    let on_shell = move |ev: Event| {
        // An empty field means "use the default shell": the patch sets the value to null.
        let value = event_target_value(&ev);
        let patch = if value.trim().is_empty() {
            patch_for(&["terminal", "shell"], Value::Null)
        } else {
            patch_for(&["terminal", "shell"], Value::String(value))
        };
        act_settings::update(ctx, errors, act_settings::TERMINAL_SHELL.to_owned(), patch);
    };

    let number = |path: &'static str, range: (u32, u32), label: &'static str| {
        move |ev: Event| {
            let raw = event_target_value(&ev);
            let checked = parse_number(&raw).filter(|value| range_error(*value, range, label).is_none());
            if let Some(number) = checked {
                let leaf = path.trim_start_matches("terminal.");
                let patch = patch_for(&["terminal", leaf], Value::from(number));
                act_settings::update(ctx, errors, path.to_owned(), patch);
            } else {
                let message = match parse_number(&raw) {
                    Some(value) => range_error(value, range, label).unwrap_or_default(),
                    None => format!("{label} must be a whole number"),
                };
                errors.set(Some(SettingError { path: path.to_owned(), message }));
            }
        }
    };
    let on_scrollback = number(act_settings::SCROLLBACK, SCROLLBACK_RANGE, "Scrollback");
    let on_idle = number(act_settings::IDLE_MINUTES, IDLE_RANGE, "Idle minutes");

    view! {
        <section class="settings-pane terminal-pane" aria-labelledby="terminal-title">
            <h3 id="terminal-title">"Terminal"</h3>
            <div class="settings-field">
                <label for="terminal-shell">"Shell"</label>
                <input id="terminal-shell" type="text" prop:value=shell on:change=on_shell />
                <span class="settings-hint">{hint}</span>
                {field_error(errors, act_settings::TERMINAL_SHELL.to_owned())}
            </div>
            <div class="settings-field">
                <label for="terminal-scrollback">"Scrollback lines (1000 to 10000)"</label>
                <input
                    id="terminal-scrollback"
                    type="number"
                    min="1000"
                    max="10000"
                    prop:value=scrollback
                    on:change=on_scrollback
                />
                {field_error(errors, act_settings::SCROLLBACK.to_owned())}
            </div>
            <div class="settings-field">
                <label for="terminal-idle">"Idle minutes before an exited terminal is reaped (5 to 1440)"</label>
                <input id="terminal-idle" type="number" min="5" max="1440" prop:value=idle on:change=on_idle />
                {field_error(errors, act_settings::IDLE_MINUTES.to_owned())}
            </div>
        </section>
    }
}
