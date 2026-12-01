//! Session controls: turns what an agent reports (ACP config options, modes, the untyped legacy `models` list) into
//! one [`SessionControls`] snapshot, and decides which values may be set.
//!
//! Which control sits where is UX only; correctness never depends on [`ControlKind`]. A source the agent does not
//! report produces no control: Dirigent never invents a list.

mod open;
mod state;

use std::collections::BTreeMap;

use agent_client_protocol::v1::schema::{
    SessionConfigKind, SessionConfigOption, SessionConfigOptionCategory, SessionConfigSelectOption,
    SessionConfigSelectOptions, SessionModeState,
};
use dirigent_types::{
    ControlChoice, ControlKind, ControlOption, ControlSource, ControlValue, SessionControls,
};
use serde_json::Value;

pub(crate) use open::{new_session, remember};
pub(crate) use state::ControlState;

/// The legacy `models` object of a `session/new` response (older ACP draft, still sent by Kiro, Hermes, Grok).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyModels {
    /// `currentModelId`.
    pub current: String,
    /// `availableModels`, entries without a `modelId` skipped.
    pub available: Vec<LegacyModel>,
}

/// One entry of `availableModels`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyModel {
    /// `modelId`.
    pub id: String,
    /// `name`, or the id when the agent sent none.
    pub name: String,
    /// `description`.
    pub description: Option<String>,
}

/// Reads the legacy models from a `session/new` response (or from the `models` object itself). Tolerant: anything
/// that does not look right yields `None` or a skipped entry, never a panic.
pub(crate) fn parse_legacy_models(raw: &Value) -> Option<LegacyModels> {
    let models = raw.get("models").unwrap_or(raw);
    let current = models.get("currentModelId")?.as_str()?.to_owned();
    let text = |entry: &Value, key: &str| entry.get(key).and_then(Value::as_str).map(str::to_owned);
    let available: Vec<LegacyModel> = models
        .get("availableModels")?
        .as_array()?
        .iter()
        .filter_map(|entry| {
            let id = text(entry, "modelId").filter(|id| !id.is_empty())?;
            let name = text(entry, "name").filter(|name| !name.is_empty()).unwrap_or_else(|| id.clone());
            Some(LegacyModel { id, name, description: text(entry, "description") })
        })
        .collect();
    (!available.is_empty()).then_some(LegacyModels { current, available })
}

/// The id of the control that mirrors the ACP `modes`.
pub(crate) const MODE_ID: &str = "mode";
/// The id of the control that mirrors the legacy models.
pub(crate) const LEGACY_MODEL_ID: &str = "model";

/// Merges the three sources into one snapshot. Config options come first, in the agent's order; modes are hidden
/// when a config option is a mode, legacy models when a config option is a model.
pub(crate) fn normalise(
    modes: Option<&SessionModeState>,
    options: Option<&[SessionConfigOption]>,
    legacy: Option<&LegacyModels>,
) -> SessionControls {
    let mut list: Vec<ControlOption> = options.unwrap_or_default().iter().filter_map(config_option).collect();
    if let Some(modes) = modes.filter(|_| !list.iter().any(|o| o.kind == ControlKind::Mode)) {
        list.push(mode_option(modes));
    }
    if let Some(legacy) = legacy.filter(|_| !list.iter().any(|o| o.kind == ControlKind::Model)) {
        list.push(legacy_option(legacy));
    }
    SessionControls { options: list }
}

fn kind_of(category: Option<&SessionConfigOptionCategory>, id: &str) -> ControlKind {
    match category {
        Some(SessionConfigOptionCategory::Model) => ControlKind::Model,
        Some(SessionConfigOptionCategory::Mode) => ControlKind::Mode,
        Some(SessionConfigOptionCategory::ThoughtLevel) => ControlKind::Reasoning,
        Some(SessionConfigOptionCategory::ModelConfig) => ControlKind::ModelSetting,
        Some(SessionConfigOptionCategory::Other(name)) if name == "speed" => ControlKind::Speed,
        Some(_) => ControlKind::Other,
        None => match id {
            "model" => ControlKind::Model,
            "mode" => ControlKind::Mode,
            "reasoning_effort" | "effort" | "thought_level" | "thinking" => ControlKind::Reasoning,
            "fast_mode" | "fast" | "speed" | "service_tier" => ControlKind::Speed,
            _ => ControlKind::Other,
        },
    }
}

fn choice(option: &SessionConfigSelectOption, group: Option<&str>) -> ControlChoice {
    ControlChoice {
        value: option.value.to_string(),
        name: option.name.clone(),
        description: option.description.clone(),
        group: group.map(str::to_owned),
    }
}

fn config_option(option: &SessionConfigOption) -> Option<ControlOption> {
    let (value, choices) = match &option.kind {
        SessionConfigKind::Select(select) => {
            let choices = match &select.options {
                SessionConfigSelectOptions::Ungrouped(list) => list.iter().map(|o| choice(o, None)).collect(),
                SessionConfigSelectOptions::Grouped(groups) => {
                    groups.iter().flat_map(|g| g.options.iter().map(|o| choice(o, Some(&g.name)))).collect()
                }
                _ => return None,
            };
            (ControlValue::Select(select.current_value.to_string()), choices)
        }
        SessionConfigKind::Boolean(flag) => (ControlValue::Toggle(flag.current_value), Vec::new()),
        _ => return None,
    };
    let id = option.id.to_string();
    Some(ControlOption {
        kind: kind_of(option.category.as_ref(), &id),
        id,
        name: option.name.clone(),
        description: option.description.clone(),
        source: ControlSource::ConfigOption,
        value,
        choices,
    })
}

fn mode_option(modes: &SessionModeState) -> ControlOption {
    let choices = modes
        .available_modes
        .iter()
        .map(|mode| ControlChoice {
            value: mode.id.to_string(),
            name: mode.name.clone(),
            description: mode.description.clone(),
            group: None,
        })
        .collect();
    ControlOption {
        id: MODE_ID.to_owned(),
        name: "Mode".to_owned(),
        description: None,
        kind: ControlKind::Mode,
        source: ControlSource::Mode,
        value: ControlValue::Select(modes.current_mode_id.to_string()),
        choices,
    }
}

fn legacy_option(legacy: &LegacyModels) -> ControlOption {
    let choices = legacy
        .available
        .iter()
        .map(|m| ControlChoice {
            value: m.id.clone(),
            name: m.name.clone(),
            description: m.description.clone(),
            group: None,
        })
        .collect();
    ControlOption {
        id: LEGACY_MODEL_ID.to_owned(),
        name: "Model".to_owned(),
        description: None,
        kind: ControlKind::Model,
        source: ControlSource::LegacyModel,
        value: ControlValue::Select(legacy.current.clone()),
        choices,
    }
}

/// Checks `value` against the control `id` of `current` before anything is sent.
///
/// # Errors
/// The reason, when the id is unknown, the control cannot be set by Dirigent, or the value is not one of its choices.
pub(crate) fn validate<'a>(
    current: &'a SessionControls,
    id: &str,
    value: &ControlValue,
) -> Result<&'a ControlOption, String> {
    let option = current.get(id).ok_or_else(|| format!("the agent reports no control `{id}`"))?;
    match (&option.value, value) {
        (ControlValue::Select(_), ControlValue::Select(wanted)) => {
            if option.choices.iter().any(|c| &c.value == wanted) {
                Ok(option)
            } else {
                Err(format!("`{wanted}` is not a choice of `{id}`"))
            }
        }
        (ControlValue::Toggle(_), ControlValue::Toggle(_)) => Ok(option),
        _ => Err(format!("`{id}` does not take that kind of value")),
    }
}

/// The picks that still apply to `current`, in the order of its options: vanished ids and values are dropped.
#[must_use]
pub fn apply_picks(
    picks: &BTreeMap<String, ControlValue>,
    current: &SessionControls,
) -> Vec<(String, ControlValue)> {
    current
        .options
        .iter()
        .filter_map(|option| {
            let pick = picks.get(&option.id)?;
            validate(current, &option.id, pick).ok()?;
            Some((option.id.clone(), pick.clone()))
        })
        .collect()
}

#[cfg(test)]
#[path = "controls_tests.rs"]
mod tests;
