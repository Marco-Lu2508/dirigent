//! Appearance routes (P5 PFL7): read the appearance settings, and change them with a validated patch.
//!
//! The server checks the locale against `dirigent_i18n::Locale`, the theme against [`THEME_NAMES`] and the bounded
//! numbers against the constants of `dirigent_types`. Every refusal names the field and never echoes the value.

use std::path::Path;

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::routing::get;
use dirigent_i18n::Locale;
use dirigent_protocol::api::ErrorCode;
use dirigent_protocol::routes;
use dirigent_types::{
    AppearanceSettings, CHAT_WIDTH_EM_MAX, CHAT_WIDTH_EM_MIN, CORNER_RADIUS_MAX, CORNER_RADIUS_MIN,
    GlobalEvent, TEXT_PERCENT_MAX, TEXT_PERCENT_MIN,
};
use serde_json::{Map, Value, json};

use crate::app::AppState;
use crate::appearance::custom_css_store;
use crate::appearance::wallpaper_store;
use crate::error::HttpError;

/// Theme names the server accepts: `system`, then the catalogue of `dirigent-ui` (`theme/catalog.rs`, `THEMES`).
/// The server cannot depend on the browser crate, so the list is repeated here; keep the two in step.
pub const THEME_NAMES: [&str; 15] = [
    "system",
    "light",
    "dark",
    "solarized-light",
    "solarized-dark",
    "nord",
    "dracula",
    "gruvbox-dark",
    "gruvbox-light",
    "one-dark",
    "github-light",
    "github-dark",
    "monokai",
    "tokyo-night",
    "catppuccin-latte",
];

/// The appearance routes: read the section, and change it with a patch.
pub(crate) fn router() -> Router<AppState> {
    Router::new().route(routes::APPEARANCE, get(get_appearance).put(put_appearance))
}

/// `GET /api/v1/appearance`: the current appearance settings.
pub async fn get_appearance(State(state): State<AppState>) -> Json<AppearanceSettings> {
    Json(state.settings.get().appearance.clone())
}

/// `PUT /api/v1/appearance`: validates the patch (a JSON object of appearance keys), merges it into the settings,
/// publishes `SettingsChanged` and returns the new appearance section.
///
/// # Errors
///
/// `BadRequest` naming the field when a value is out of range or not accepted; nothing changes then.
pub async fn put_appearance(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<AppearanceSettings>, HttpError> {
    let Value::Object(patch) = &body else {
        return Err(HttpError::new(ErrorCode::BadRequest, "appearance: the body must be a JSON object"));
    };
    check_appearance(patch, &state.config.data_dir)?;
    let settings = state
        .settings
        .update(&json!({ "appearance": body }))
        .map_err(|err| HttpError::new(ErrorCode::BadRequest, err.to_string()))?;
    let snapshot = (*settings).clone();
    state.hub.publish_global(GlobalEvent::SettingsChanged(Box::new(snapshot.clone())));
    Ok(Json(snapshot.appearance))
}

/// Checks the values of an appearance patch. `null` means "reset to the default", so it is always accepted here.
/// Keys this function does not know are left to the settings patch, which refuses unknown keys by name.
fn check_appearance(patch: &Map<String, Value>, root: &Path) -> Result<(), HttpError> {
    for (key, value) in patch {
        if value.is_null() {
            continue;
        }
        match key.as_str() {
            "locale" => check_locale(value)?,
            "theme" => check_theme(value)?,
            "custom_css_id" => check_stored(value, key, |id| custom_css_store::find(root, id).is_some())?,
            "wallpaper_id" => check_stored(value, key, |id| wallpaper_store::find(root, id).is_some())?,
            "corner_radius" => {
                check_bounded(value, key, u64::from(CORNER_RADIUS_MIN), u64::from(CORNER_RADIUS_MAX))?;
            }
            "chat_width_em" => {
                check_bounded(value, key, u64::from(CHAT_WIDTH_EM_MIN), u64::from(CHAT_WIDTH_EM_MAX))?;
            }
            "text_percent" => {
                check_bounded(value, key, u64::from(TEXT_PERCENT_MIN), u64::from(TEXT_PERCENT_MAX))?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// A locale must be one of the ten tags.
fn check_locale(value: &Value) -> Result<(), HttpError> {
    match value.as_str().map(Locale::parse) {
        Some(Ok(_)) => Ok(()),
        _ => Err(refused("locale")),
    }
}

/// A theme must be `system` or a catalogue name.
fn check_theme(value: &Value) -> Result<(), HttpError> {
    match value.as_str() {
        Some(name) if THEME_NAMES.contains(&name) => Ok(()),
        _ => Err(refused("theme")),
    }
}

/// An id must be a string that names a stored object (`exists`). The 400 names the field, never the id.
fn check_stored(value: &Value, key: &str, exists: impl Fn(&str) -> bool) -> Result<(), HttpError> {
    match value.as_str() {
        Some(id) if exists(id) => Ok(()),
        _ => Err(refused(key)),
    }
}

/// A bounded number must be a whole number within `min..=max`.
fn check_bounded(value: &Value, key: &str, min: u64, max: u64) -> Result<(), HttpError> {
    match value.as_u64() {
        Some(n) if (min..=max).contains(&n) => Ok(()),
        _ => Err(refused(key)),
    }
}

/// The 400 for one refused field: names the field, never the value.
fn refused(field: &str) -> HttpError {
    HttpError::new(ErrorCode::BadRequest, format!("appearance.{field}: not an accepted value"))
}
