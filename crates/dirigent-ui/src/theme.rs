//! Theme for the settings page: the pure `attrs` mapping, the picker, and the application of the attributes to
//! `<html>`. The light palette lives in `style/theme.css`; the dark tokens are the defaults of `style/main.css`.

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

    /// Relative luminance of an sRGB colour given as `#rrggbb`, per WCAG 2.x.
    fn luminance(hex: &str) -> f64 {
        let value = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
        let channel = |shift: u32| {
            let c = f64::from((value >> shift) & 0xff) / 255.0;
            if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    fn contrast(a: &str, b: &str) -> f64 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    /// Reads `--name: #hex;` declarations from a CSS block that starts at `selector`.
    fn token(css: &str, selector: &str, name: &str) -> String {
        let block = css.split(selector).nth(1).unwrap_or_default();
        let block = block.split('}').next().unwrap_or_default();
        let key = format!("--{name}:");
        let value = block.split(&key).nth(1).unwrap_or_default();
        value.split(';').next().unwrap_or_default().trim().to_owned()
    }

    #[test]
    fn light_palette_text_pairs_meet_wcag_aa() {
        let css = include_str!("../style/theme.css");
        for bg in ["bg", "surface"] {
            let bg_hex = token(css, "[data-theme=\"light\"]", bg);
            for fg in ["text", "muted", "accent", "danger"] {
                let fg_hex = token(css, "[data-theme=\"light\"]", fg);
                let ratio = contrast(&fg_hex, &bg_hex);
                assert!(ratio >= 4.5, "{fg} {fg_hex} on {bg} {bg_hex} is {ratio:.2}:1");
            }
        }
    }

    #[test]
    fn dark_palette_text_pairs_meet_wcag_aa() {
        let css = include_str!("../style/main.css");
        for bg in ["bg", "surface"] {
            let bg_hex = token(css, ":root", bg);
            for fg in ["text", "muted", "accent", "danger"] {
                let fg_hex = token(css, ":root", fg);
                let ratio = contrast(&fg_hex, &bg_hex);
                assert!(ratio >= 4.5, "{fg} {fg_hex} on {bg} {bg_hex} is {ratio:.2}:1");
            }
        }
    }
}

/// Whether the browser prefers a dark colour scheme.
fn system_prefers_dark() -> bool {
    window().match_media("(prefers-color-scheme: dark)").ok().flatten().is_some_and(|query| query.matches())
}

/// Writes the attributes to `<html>`: `data-theme`, and the root font size as an inline style.
fn apply(attrs: &ThemeAttrs) {
    if let Some(html) = document().document_element() {
        // A failed write only happens on a node that is not an element, and `<html>` always is one.
        let _ = html.set_attribute("data-theme", &attrs.data_theme);
        let _ = html.set_attribute("style", &format!("font-size: {}%", attrs.font_size_percent));
    }
}

/// Colour theme and text size. Each change sends its own patch; `<html>` follows the stored settings.
#[component]
pub fn ThemePicker(ctx: Ctx, errors: SettingErrors) -> impl IntoView {
    let prefers_dark = RwSignal::new(system_prefers_dark());
    Effect::new(move |_| {
        let appearance = ctx.state.with(|s| s.settings.appearance.clone());
        apply(&attrs(&appearance, prefers_dark.get()));
    });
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
