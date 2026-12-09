//! The settings page: one section per settings group, each control a typed field. A change sends a merge patch
//! built by `patch_for`; the server's answer replaces the stored settings, and a refused patch shows the server's
//! message next to the control that sent it.

use dirigent_protocol::PROTOCOL_VERSION;
use dirigent_types::{Settings, ShortcutSettings};
use leptos::prelude::*;
use serde_json::{Map, Value, json};

use crate::act_settings::{self, SettingError, SettingErrors};
use crate::app::Ctx;
use crate::settings::{appearance, backup, docs, layout_reset, terminal_pane, update, voice};
use crate::shortcut_recorder::ShortcutRecorder;
use crate::theme::ThemePicker;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum SettingsTab {
    #[default]
    Appearance,
    General,
    Conversation,
    Shortcuts,
    Environment,
    System,
}

const SETTINGS_TABS: [(SettingsTab, &str); 6] = [
    (SettingsTab::Appearance, "Appearance"),
    (SettingsTab::General, "General"),
    (SettingsTab::Conversation, "Conversation & Files"),
    (SettingsTab::Shortcuts, "Shortcuts"),
    (SettingsTab::Environment, "Voice & Terminal"),
    (SettingsTab::System, "Backup, Docs & System"),
];

/// Builds the RFC 7396 merge patch that sets the key at `path` to `value`: `["a", "b"]` and `1` give `{"a":{"b":1}}`.
#[must_use]
pub fn patch_for(path: &[&str], value: Value) -> Value {
    path.iter().rev().fold(value, |inner, key| {
        let mut map = Map::new();
        map.insert((*key).to_owned(), inner);
        Value::Object(map)
    })
}

/// The server's message for `path`, rendered as an alert, when the last refused patch was for that control.
pub fn field_error(errors: SettingErrors, path: String) -> impl IntoView {
    move || {
        act_settings::error_for(errors, &path).map(|message| {
            view! { <span role="alert" class="field-error">{message}</span> }
        })
    }
}

/// Settings page. Sections follow the settings groups; every control sends its own patch.
#[component]
pub fn SettingsPanel(ctx: Ctx) -> impl IntoView {
    let errors: SettingErrors = RwSignal::new(None);
    let tab = RwSignal::new(SettingsTab::Appearance);
    view! {
        <section class="settings" aria-labelledby="settings-title">
            <div class="wb-panel-head">
                <div>
                    <h2 id="settings-title">"Settings"</h2>
                    <p class="muted">"Workspace appearance, behavior, shortcuts and system preferences."</p>
                </div>
            </div>
            <div class="wb-settings-shell">
                <nav class="wb-settings-nav" aria-label="Settings categories">
                    {SETTINGS_TABS
                        .into_iter()
                        .map(|(target, label)| {
                            view! {
                                <button
                                    type="button"
                                    class="wb-settings-nav-btn"
                                    aria-current=move || if tab.get() == target { "page" } else { "false" }
                                    on:click=move |_| tab.set(target)
                                >
                                    {label}
                                </button>
                            }
                        })
                        .collect_view()}
                </nav>
                <div class="wb-settings-body">
                    {move || match tab.get() {
                        SettingsTab::Appearance => view! {
                            <ThemePicker ctx=ctx errors=errors />
                            <appearance::AppearancePane ctx=ctx />
                        }
                        .into_any(),
                        SettingsTab::General => view! {
                            <SettingsGeneral ctx=ctx errors=errors />
                            <layout_reset::LayoutResetButton ctx=ctx />
                        }
                        .into_any(),
                        SettingsTab::Conversation => view! {
                            <SettingsConversation ctx=ctx errors=errors />
                            <SettingsAttachments ctx=ctx errors=errors />
                        }
                        .into_any(),
                        SettingsTab::Shortcuts => view! {
                            <SettingsShortcuts ctx=ctx errors=errors />
                        }
                        .into_any(),
                        SettingsTab::Environment => view! {
                            <voice::VoicePane ctx=ctx />
                            <terminal_pane::TerminalPane ctx=ctx />
                        }
                        .into_any(),
                        SettingsTab::System => view! {
                            <backup::BackupPane ctx=ctx />
                            <docs::DocsPane ctx=ctx />
                            <update::UpdatePane ctx=ctx />
                            <SettingsSystem />
                        }
                        .into_any(),
                    }}
                </div>
            </div>
        </section>
    }
}

/// A checkbox bound to a boolean setting.
#[component]
fn BoolField(
    /// Shared app context.
    ctx: Ctx,
    /// Settings errors slot.
    errors: SettingErrors,
    /// Path in the settings document.
    path: &'static [&'static str],
    /// Visible label.
    label: &'static str,
    /// Reads the value from the settings document.
    get: fn(&Settings) -> bool,
) -> impl IntoView {
    let dotted = path.join(".");
    let id = dotted.replace('.', "-");
    let error = field_error(errors, dotted.clone());
    view! {
        <div class="settings-field">
            <label>
                <input
                    type="checkbox"
                    id=id
                    prop:checked=move || ctx.state.with(|s| get(&s.settings))
                    on:change=move |ev| {
                        let checked = event_target_checked(&ev);
                        act_settings::update(ctx, errors, dotted.clone(), patch_for(path, json!(checked)));
                    }
                />
                " "
                {label}
            </label>
            {error}
        </div>
    }
}

/// A whole-number input bound to a numeric setting. Input that is not a whole number is refused locally.
#[component]
fn NumberField(
    /// Shared app context.
    ctx: Ctx,
    /// Settings errors slot.
    errors: SettingErrors,
    /// Path in the settings document.
    path: &'static [&'static str],
    /// Visible label, with the unit.
    label: &'static str,
    /// Reads the value from the settings document.
    get: fn(&Settings) -> u64,
) -> impl IntoView {
    let dotted = path.join(".");
    let id = dotted.replace('.', "-");
    let error = field_error(errors, dotted.clone());
    view! {
        <div class="settings-field">
            <label for=id.clone()>{label}</label>
            <input
                type="number"
                id=id
                min="0"
                step="1"
                prop:value=move || ctx.state.with(|s| get(&s.settings).to_string())
                on:change=move |ev| {
                    let text = event_target_value(&ev);
                    match text.trim().parse::<u64>() {
                        Ok(number) => act_settings::update(ctx, errors, dotted.clone(), patch_for(path, json!(number))),
                        Err(_) => errors.set(Some(SettingError {
                            path: dotted.clone(),
                            message: "Enter a whole number.".to_owned(),
                        })),
                    }
                }
            />
            {error}
        </div>
    }
}

/// A text input bound to a string setting. An empty value sends `null`, which clears the setting.
#[component]
fn TextField(
    /// Shared app context.
    ctx: Ctx,
    /// Settings errors slot.
    errors: SettingErrors,
    /// Path in the settings document.
    path: &'static [&'static str],
    /// Visible label.
    label: &'static str,
    /// Reads the value from the settings document.
    get: fn(&Settings) -> String,
) -> impl IntoView {
    let dotted = path.join(".");
    let id = dotted.replace('.', "-");
    let error = field_error(errors, dotted.clone());
    view! {
        <div class="settings-field">
            <label for=id.clone()>{label}</label>
            <input
                type="text"
                id=id
                prop:value=move || ctx.state.with(|s| get(&s.settings))
                on:change=move |ev| {
                    let text = event_target_value(&ev);
                    let value = if text.trim().is_empty() { Value::Null } else { json!(text.trim()) };
                    act_settings::update(ctx, errors, dotted.clone(), patch_for(path, value));
                }
            />
            {error}
        </div>
    }
}

#[component]
fn SettingsGeneral(ctx: Ctx, errors: SettingErrors) -> impl IntoView {
    view! {
        <section class="settings-section" aria-labelledby="settings-general">
            <h3 id="settings-general">"General"</h3>
            <TextField ctx=ctx errors=errors path=&["general", "default_agent"] label="Default agent"
                get=|s| s.general.default_agent.as_ref().map_or_else(String::new, ToString::to_string) />
            <TextField ctx=ctx errors=errors path=&["general", "default_project"] label="Default project"
                get=|s| s.general.default_project.as_ref().map_or_else(String::new, ToString::to_string) />
            <RootsField ctx=ctx errors=errors />
        </section>
    }
}

/// Allowed project roots, one absolute folder per line.
#[component]
fn RootsField(ctx: Ctx, errors: SettingErrors) -> impl IntoView {
    let error = field_error(errors, "general.project_roots".to_owned());
    view! {
        <div class="settings-field">
            <label for="general-project_roots">"Project roots, one absolute folder per line"</label>
            <textarea
                id="general-project_roots"
                prop:value=move || ctx.state.with(|s| s.settings.general.project_roots.join("\n"))
                on:change=move |ev| {
                    let roots: Vec<String> = event_target_value(&ev)
                        .lines()
                        .map(str::trim)
                        .filter(|line| !line.is_empty())
                        .map(str::to_owned)
                        .collect();
                    act_settings::update(
                        ctx,
                        errors,
                        "general.project_roots".to_owned(),
                        patch_for(&["general", "project_roots"], json!(roots)),
                    );
                }
            ></textarea>
            {error}
        </div>
    }
}

#[component]
fn SettingsConversation(ctx: Ctx, errors: SettingErrors) -> impl IntoView {
    view! {
        <section class="settings-section" aria-labelledby="settings-conversation">
            <h3 id="settings-conversation">"Conversation"</h3>
            <BoolField ctx=ctx errors=errors path=&["conversation", "auto_title"]
                label="Name sessions after their first prompt" get=|s| s.conversation.auto_title />
            <BoolField ctx=ctx errors=errors path=&["conversation", "queue_pause_after_cancel"]
                label="Pause the queue after a cancelled or failed turn" get=|s| s.conversation.queue_pause_after_cancel />
            <BoolField ctx=ctx errors=errors path=&["conversation", "expand_thoughts"]
                label="Show thoughts expanded" get=|s| s.conversation.expand_thoughts />
            <NumberField ctx=ctx errors=errors path=&["conversation", "fork_replay_max_chars"]
                label="Largest fork replay, in characters" get=|s| u64::from(s.conversation.fork_replay_max_chars) />
        </section>
    }
}

#[component]
fn SettingsAttachments(ctx: Ctx, errors: SettingErrors) -> impl IntoView {
    view! {
        <section class="settings-section" aria-labelledby="settings-attachments">
            <h3 id="settings-attachments">"Attachments"</h3>
            <NumberField ctx=ctx errors=errors path=&["attachments", "max_image_bytes"]
                label="Largest image, in bytes" get=|s| s.attachments.max_image_bytes />
            <NumberField ctx=ctx errors=errors path=&["attachments", "max_text_bytes"]
                label="Largest text file, in bytes" get=|s| s.attachments.max_text_bytes />
            <NumberField ctx=ctx errors=errors path=&["attachments", "max_per_message"]
                label="Most attachments per message" get=|s| u64::from(s.attachments.max_per_message) />
            <NumberField ctx=ctx errors=errors path=&["attachments", "max_total_bytes"]
                label="Largest total per message, in bytes" get=|s| s.attachments.max_total_bytes />
        </section>
    }
}

#[component]
fn SettingsShortcuts(ctx: Ctx, errors: SettingErrors) -> impl IntoView {
    view! {
        <section class="settings-section" aria-labelledby="settings-shortcuts">
            <h3 id="settings-shortcuts">"Shortcuts"</h3>
            <ShortcutRecorder ctx=ctx errors=errors action="send" label="Send"
                current=|s: &ShortcutSettings| s.send.clone() />
            <ShortcutRecorder ctx=ctx errors=errors action="newline" label="New line"
                current=|s: &ShortcutSettings| s.newline.clone() />
            <ShortcutRecorder ctx=ctx errors=errors action="queue" label="Queue"
                current=|s: &ShortcutSettings| s.queue.clone() />
            <ShortcutRecorder ctx=ctx errors=errors action="steer" label="Steer"
                current=|s: &ShortcutSettings| s.steer.clone() />
            <ShortcutRecorder ctx=ctx errors=errors action="cancel" label="Cancel turn"
                current=|s: &ShortcutSettings| s.cancel.clone() />
        </section>
    }
}

/// The protocol version the UI was built against. The server version is not in the client state, so it is not shown.
#[component]
fn SettingsSystem() -> impl IntoView {
    view! {
        <section class="settings-section" aria-labelledby="settings-system">
            <h3 id="settings-system">"System"</h3>
            <p>"Protocol version: " {PROTOCOL_VERSION}</p>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use dirigent_types::Settings;
    use serde_json::json;

    use super::patch_for;

    #[test]
    fn patch_for_nests_one_object_per_key() {
        assert_eq!(patch_for(&["a", "b"], json!(1)), json!({"a": {"b": 1}}));
        assert_eq!(patch_for(&["general"], json!(null)), json!({"general": null}));
        assert_eq!(patch_for(&[], json!(true)), json!(true));
    }

    #[test]
    fn patch_for_round_trips_through_apply_patch() {
        let settings = Settings::default();
        let patched = settings
            .apply_patch(&patch_for(&["conversation", "auto_title"], json!(false)))
            .unwrap_or_else(|err| panic!("patch refused: {err}"));
        assert!(!patched.conversation.auto_title);
        assert_eq!(patched.conversation.fork_replay_max_chars, settings.conversation.fork_replay_max_chars);
    }

    #[test]
    fn a_refused_patch_is_an_error_not_a_silent_change() {
        let settings = Settings::default();
        let refused = settings.apply_patch(&patch_for(&["attachments", "max_per_message"], json!(0)));
        assert!(refused.is_err());
    }
}
