//! Theme for the settings page: the pure `attrs` mapping, the picker, and the application of the attributes to
//! `<html>`. The colour tokens of every theme come from `catalog.rs` and are written as one `<style>` element by
//! `css.rs`; `style/main.css` keeps the structural tokens and the dark defaults.

pub mod catalog;
pub mod css;
pub mod links;
pub mod motion;
pub mod text_scale;
pub mod wallpaper;

use dirigent_types::{AppearanceSettings, TEXT_PERCENT_MAX, TEXT_PERCENT_MIN};
use leptos::prelude::*;
use serde_json::json;

use crate::act_settings::{self, SettingErrors};
use crate::app::Ctx;
use crate::panel_settings::{field_error, patch_for};

/// What `<html>` carries for the chosen appearance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeAttrs {
    /// Value of `data-theme`: `light`, `dark`, or the name of a catalogue theme.
    pub data_theme: String,
    /// Root font size in percent of the browser default, clamped to the accepted range.
    pub font_size_percent: u32,
}

/// The `<html>` attributes for `appearance`. `system` follows `prefers_dark`, the browser's colour scheme; any other
/// name (`light`, `dark`, or a theme of the catalogue) is used as it is.
#[must_use]
pub fn attrs(appearance: &AppearanceSettings, prefers_dark: bool) -> ThemeAttrs {
    let data_theme = match appearance.theme.as_str() {
        "system" => (if prefers_dark { "dark" } else { "light" }).to_owned(),
        other => other.to_owned(),
    };
    let percent = appearance.text_percent.clamp(TEXT_PERCENT_MIN, TEXT_PERCENT_MAX);
    ThemeAttrs { data_theme, font_size_percent: u32::from(percent) }
}

#[cfg(test)]
mod tests {
    use dirigent_types::AppearanceSettings;

    use super::attrs;

    fn appearance(theme: &str, text_percent: u8) -> AppearanceSettings {
        AppearanceSettings { theme: theme.to_owned(), text_percent, ..AppearanceSettings::default() }
    }

    #[test]
    fn attrs_table_maps_each_theme_and_size() {
        let cases = [
            ("light", 90, "light", 90),
            ("light", 100, "light", 100),
            ("dark", 115, "dark", 115),
            ("system", 100, "light", 100),
            ("solarized", 100, "solarized", 100),
            // Out-of-range sizes are clamped to the accepted range rather than applied as they are.
            ("dark", 10, "dark", 85),
            ("dark", 250, "dark", 130),
        ];
        for (theme, size, data_theme, percent) in cases {
            let got = attrs(&appearance(theme, size), false);
            assert_eq!(got.data_theme, data_theme, "theme {theme}");
            assert_eq!(got.font_size_percent, percent, "size {size}");
        }
    }

    #[test]
    fn system_follows_the_browser_preference() {
        let system = appearance("system", 100);
        assert_eq!(attrs(&system, true).data_theme, "dark");
        assert_eq!(attrs(&system, false).data_theme, "light");
        // An explicit choice ignores the preference.
        assert_eq!(attrs(&appearance("light", 100), true).data_theme, "light");
    }
}

/// Whether the browser prefers a dark colour scheme.
fn system_prefers_dark() -> bool {
    window().match_media("(prefers-color-scheme: dark)").ok().flatten().is_some_and(|query| query.matches())
}

/// Whether the browser asks for reduced motion (`prefers-reduced-motion: reduce`).
fn system_prefers_reduced_motion() -> bool {
    window()
        .match_media("(prefers-reduced-motion: reduce)")
        .ok()
        .flatten()
        .is_some_and(|query| query.matches())
}

/// Writes the attributes to `<html>`: `data-theme`, and as an inline style the root font size and `--motion`.
fn apply(attrs: &ThemeAttrs, motion: &str) {
    if let Some(html) = document().document_element() {
        // A failed write only happens on a node that is not an element, and `<html>` always is one.
        let _ = html.set_attribute("data-theme", &attrs.data_theme);
        let style =
            format!("font-size: {}; --motion: {motion}", text_scale::root_font_size(attrs.font_size_percent));
        let _ = html.set_attribute("style", &style);
    }
}

/// Applies one appearance to `<html>`: theme, text size and reduced motion. This is the single apply path —
/// the global [`GlobalTheme`] effect calls it from the first bootstrap onwards, so a stored theme is in
/// effect on every load instead of only after a visit to Settings → Appearance (audit 05 F01).
pub(crate) fn apply_appearance(appearance: &AppearanceSettings, prefers_dark: bool, prefers_reduced: bool) {
    let reduced = motion::effective_reduced(appearance.reduced_motion, prefers_reduced);
    let motion_value = motion::motion_for(&appearance.theme, reduced);
    apply(&attrs(appearance, prefers_dark), motion_value);
}

/// Follows one `matchMedia` query for the app's lifetime: `target` is set now and on every OS change.
/// The callback is leaked on purpose — the app root never unmounts, and a dropped closure would make the
/// browser call into freed Rust.
fn watch_media(query: &'static str, target: RwSignal<bool>) {
    use wasm_bindgen::JsCast as _;

    let evaluate = move || window().match_media(query).ok().flatten().is_some_and(|query| query.matches());
    target.set(evaluate());
    let Ok(Some(list)) = window().match_media(query) else { return };
    let listener =
        wasm_bindgen::closure::Closure::wrap(Box::new(move || target.set(evaluate())) as Box<dyn Fn()>);
    let _ = list
        .add_listener_with_opt_callback(Some(listener.as_ref().unchecked_ref::<web_sys::js_sys::Function>()));
    listener.forget();
}

/// Applies the stored theme, text size and reduced motion from the first render on, and keeps following
/// `SettingsChanged` broadcasts and OS colour-scheme / reduced-motion changes. Renders nothing.
#[component]
pub fn GlobalTheme(ctx: Ctx) -> impl IntoView {
    inject_theme_css();
    let prefers_dark = RwSignal::new(system_prefers_dark());
    let prefers_reduced = RwSignal::new(system_prefers_reduced_motion());
    watch_media("(prefers-color-scheme: dark)", prefers_dark);
    watch_media("(prefers-reduced-motion: reduce)", prefers_reduced);
    // A memo on the appearance alone (like `AppearanceLinks`): applying on every state change would rewrite
    // the `<html>` attributes per streamed chunk.
    let appearance = Memo::new(move |_| ctx.state.with(|s| s.settings.appearance.clone()));
    Effect::new(move |_| {
        apply_appearance(&appearance.get(), prefers_dark.get(), prefers_reduced.get());
    });
}

/// Writes the generated theme CSS into `<head>` as `<style id="dirigent-theme">`, once. The text comes from
/// `css::style_text`, which only writes values that passed the grammar checks, and the native tests prove it succeeds.
pub(crate) fn inject_theme_css() {
    let doc = document();
    if doc.get_element_by_id("dirigent-theme").is_some() {
        return;
    }
    let Ok(text) = css::style_text() else { return };
    if let (Ok(style), Some(head)) = (doc.create_element("style"), doc.head()) {
        style.set_id("dirigent-theme");
        style.set_text_content(Some(&text));
        let _ = head.append_child(&style);
    }
}

/// Colour theme and text size. Each change sends its own patch; `<html>` follows the stored settings
/// through the global [`GlobalTheme`] effect (the same [`apply_appearance`] path), so this picker only
/// sends patches and never applies anything itself.
#[component]
pub fn ThemePicker(ctx: Ctx, errors: SettingErrors) -> impl IntoView {
    inject_theme_css();
    // The stored value when it is not one of the three radio choices (a catalogue theme): the radios then
    // show no selection and the note below names the active palette, so the picker never silently disagrees
    // with the applied theme.
    let unlisted = move || {
        let theme = ctx.state.with(|s| s.settings.appearance.theme.clone());
        (!["system", "light", "dark"].contains(&theme.as_str())).then_some(theme)
    };
    let themes = [("system", "Follow the browser"), ("light", "Light"), ("dark", "Dark")];
    view! {
        <section class="theme-picker" aria-labelledby="theme-picker-title">
            <h3 id="theme-picker-title">"Appearance"</h3>
            <fieldset class="theme-options">
                <legend>"Colour theme"</legend>
                {themes
                    .into_iter()
                    .map(|(name, label)| {
                        view! {
                            <label>
                                <input
                                    type="radio"
                                    name="theme"
                                    prop:checked=move || ctx.state.with(|s| s.settings.appearance.theme == name)
                                    on:change=move |_| act_settings::update(
                                        ctx,
                                        errors,
                                        "appearance.theme".to_owned(),
                                        patch_for(&["appearance", "theme"], json!(name)),
                                    )
                                />
                                " "
                                {label}
                            </label>
                        }
                    })
                    .collect_view()}
            </fieldset>
            {field_error(errors, "appearance.theme".to_owned())}
            {move || unlisted().map(|theme| view! { <p role="status" class="field-note">{format!("Active palette: {theme} — pick a preset above or set any palette in the Look pane below.")}</p> })}
            <div class="settings-field">
                <label for="appearance-text_percent">"Text size"</label>
                <select
                    id="appearance-text_percent"
                    prop:value=move || ctx.state.with(|s| s.settings.appearance.text_percent.to_string())
                    on:change=move |ev| {
                        if let Ok(percent) = event_target_value(&ev).parse::<u8>() {
                            act_settings::update(
                                ctx,
                                errors,
                                "appearance.text_percent".to_owned(),
                                patch_for(&["appearance", "text_percent"], json!(percent)),
                            );
                        }
                    }
                >
                    <option value="90">"Small"</option>
                    <option value="100">"Medium"</option>
                    <option value="115">"Large"</option>
                </select>
                {field_error(errors, "appearance.text_percent".to_owned())}
            </div>
        </section>
    }
}
