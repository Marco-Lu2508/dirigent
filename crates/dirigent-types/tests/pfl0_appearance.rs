//! PFL0 acceptance tests: the `AppearanceSettings` contract (P5 look plan, PFL0).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use dirigent_types::{AppearanceSettings, Settings};
use serde_json::json;

// Acceptance 1: a default `AppearanceSettings` survives a JSON round trip unchanged.
#[test]
fn default_appearance_round_trips() {
    let appearance = AppearanceSettings::default();
    let json = serde_json::to_value(&appearance).unwrap();
    let back: AppearanceSettings = serde_json::from_value(json).unwrap();
    assert_eq!(back, appearance);
}

// The defaults are the values the plan names.
#[test]
fn appearance_defaults_match_the_plan() {
    let d = AppearanceSettings::default();
    assert_eq!(d.locale, "en");
    assert_eq!(d.theme, "system");
    assert_eq!(d.corner_radius, 8);
    assert_eq!(d.chat_width_em, 48);
    assert_eq!(d.text_percent, 100);
    assert!(!d.reduced_motion);
    assert_eq!(d.custom_css_id, None);
    assert_eq!(d.wallpaper_id, None);
}

// Acceptance 2: settings JSON without `appearance` fills in the defaults.
#[test]
fn settings_without_appearance_take_defaults() {
    let settings: Settings = serde_json::from_value(json!({ "general": {} })).unwrap();
    assert_eq!(settings.appearance, AppearanceSettings::default());
}

// Acceptance 2, field level: an appearance object with only one key keeps the other defaults.
#[test]
fn partial_appearance_fills_missing_fields() {
    let settings: Settings = serde_json::from_value(json!({ "appearance": { "theme": "dark" } })).unwrap();
    assert_eq!(settings.appearance.theme, "dark");
    assert_eq!(settings.appearance.text_percent, 100);
    assert_eq!(settings.appearance.locale, "en");
}

// Acceptance 3: an unknown theme name passes deserialisation; validation is server-side (PFL7).
#[test]
fn unknown_theme_passes_deserialisation_and_round_trips() {
    let appearance: AppearanceSettings = serde_json::from_value(json!({ "theme": "unknown" })).unwrap();
    assert_eq!(appearance.theme, "unknown");
    let json = serde_json::to_value(&appearance).unwrap();
    assert_eq!(json["theme"], "unknown");
}

// Unknown keys inside `appearance` are refused (deny_unknown_fields).
#[test]
fn unknown_appearance_key_is_refused() {
    assert!(serde_json::from_value::<AppearanceSettings>(json!({ "no_such_key": 1 })).is_err());
}

// Validation bounds are exported for PFL7.
#[test]
fn validation_bounds_are_the_planned_ranges() {
    use dirigent_types::{
        CHAT_WIDTH_EM_MAX, CHAT_WIDTH_EM_MIN, CORNER_RADIUS_MAX, CORNER_RADIUS_MIN, TEXT_PERCENT_MAX,
        TEXT_PERCENT_MIN,
    };
    assert_eq!((CORNER_RADIUS_MIN, CORNER_RADIUS_MAX), (0, 16));
    assert_eq!((CHAT_WIDTH_EM_MIN, CHAT_WIDTH_EM_MAX), (40, 100));
    assert_eq!((TEXT_PERCENT_MIN, TEXT_PERCENT_MAX), (85, 130));
}
