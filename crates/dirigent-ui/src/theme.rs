//! Theme for the settings page: the pure `attrs` mapping, the picker, and the application of the attributes to
//! `<html>`. The light palette lives in `style/theme.css`; the dark tokens are the defaults of `style/main.css`.

use dirigent_types::{AppearanceSettings, TextSize, ThemeMode};
use leptos::prelude::*;
use serde_json::json;

use crate::act_settings::{self, SettingErrors};
use crate::app::Ctx;
use crate::panel_settings::{field_error, patch_for};

/// What `<html>` carries for the chosen appearance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeAttrs {
    /// Value of `data-theme`: `light` or `dark`.
    pub data_theme: &'static str,
    /// Root font size in percent of the browser default: 90, 100 or 115.
    pub font_size_percent: u32,
}

/// The `<html>` attributes for `appearance`. `System` follows `prefers_dark`, the browser's colour scheme.
#[must_use]
pub fn attrs(appearance: &AppearanceSettings, prefers_dark: bool) -> ThemeAttrs {
    let dark = match appearance.theme {
        ThemeMode::Light => false,
        ThemeMode::Dark => true,
        ThemeMode::System => prefers_dark,
    };
    let data_theme = if dark { "dark" } else { "light" };
    let font_size_percent = match appearance.text_size {
        TextSize::Small => 90,
        TextSize::Medium => 100,
        TextSize::Large => 115,
    };
    ThemeAttrs { data_theme, font_size_percent }
}

#[cfg(test)]
mod tests {
    use dirigent_types::{AppearanceSettings, TextSize, ThemeMode};

    use super::attrs;

    fn appearance(theme: ThemeMode, text_size: TextSize) -> AppearanceSettings {
        AppearanceSettings { theme, text_size }
    }

    #[test]
    fn attrs_table_maps_each_theme_and_size() {
        let cases = [
            (ThemeMode::Light, TextSize::Small, "light", 90),
            (ThemeMode::Light, TextSize::Medium, "light", 100),
            (ThemeMode::Dark, TextSize::Large, "dark", 115),
            (ThemeMode::System, TextSize::Medium, "light", 100),
        ];
        for (theme, size, data_theme, percent) in cases {
            let got = attrs(&appearance(theme, size), false);
            assert_eq!(got.data_theme, data_theme, "theme {theme:?}");
            assert_eq!(got.font_size_percent, percent, "size {size:?}");
        }
    }

    #[test]
    fn system_follows_the_browser_preference() {
        let system = appearance(ThemeMode::System, TextSize::Medium);
        assert_eq!(attrs(&system, true).data_theme, "dark");
        assert_eq!(attrs(&system, false).data_theme, "light");
        // An explicit choice ignores the preference.
        assert_eq!(attrs(&appearance(ThemeMode::Light, TextSize::Medium), true).data_theme, "light");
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
        let _ = html.set_attribute("data-theme", attrs.data_theme);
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
    let themes =
        [(ThemeMode::System, "Follow the browser"), (ThemeMode::Light, "Light"), (ThemeMode::Dark, "Dark")];
    view! {
        <section class="theme-picker" aria-labelledby="theme-picker-title">
            <h3 id="theme-picker-title">"Appearance"</h3>
            <fieldset class="theme-options">
                <legend>"Colour theme"</legend>
                {themes
                    .into_iter()
                    .map(|(mode, label)| {
                        view! {
                            <label>
                                <input
                                    type="radio"
                                    name="theme"
                                    prop:checked=move || ctx.state.with(|s| s.settings.appearance.theme == mode)
                                    on:change=move |_| act_settings::update(
                                        ctx,
                                        errors,
                                        "appearance.theme".to_owned(),
                                        patch_for(&["appearance", "theme"], json!(mode)),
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
                <label for="appearance-text_size">"Text size"</label>
                <select
                    id="appearance-text_size"
                    prop:value=move || ctx.state.with(|s| json!(s.settings.appearance.text_size).as_str().unwrap_or("medium").to_owned())
                    on:change=move |ev| {
                        let text = event_target_value(&ev);
                        if let Ok(size) = serde_json::from_value::<TextSize>(json!(text)) {
                            act_settings::update(
                                ctx,
                                errors,
                                "appearance.text_size".to_owned(),
                                patch_for(&["appearance", "text_size"], json!(size)),
                            );
                        }
                    }
                >
                    <option value="small">"Small"</option>
                    <option value="medium">"Medium"</option>
                    <option value="large">"Large"</option>
                </select>
                {field_error(errors, "appearance.text_size".to_owned())}
            </div>
        </section>
    }
}
