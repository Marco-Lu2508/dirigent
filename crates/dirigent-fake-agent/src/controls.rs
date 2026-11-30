//! Session controls: modes, config options, the legacy `models` field and the per-turn state echo.

use agent_client_protocol::Error;
use agent_client_protocol::v1::schema::{
    ConfigOptionUpdate, ContentBlock, NewSessionResponse, SessionConfigBoolean, SessionConfigGroupId,
    SessionConfigKind, SessionConfigOption, SessionConfigOptionCategory, SessionConfigOptionValue,
    SessionConfigSelect, SessionConfigSelectGroup, SessionConfigSelectOption, SessionConfigSelectOptions,
    SessionId, SessionMode, SessionModeState, SessionUpdate, SetSessionConfigOptionRequest,
    SetSessionConfigOptionResponse,
};
use serde_json::{Value, json};

use crate::scenario::{ConfigKind, ConfigOptionSpec, Scenario};
use crate::steps::{Vars, describe_blocks};

/// Session state: current mode, config values as strings, and how the session started.
#[derive(Debug, Clone, Default)]
pub struct Session {
    /// Current mode id; empty when the scenario declares no modes.
    pub mode: String,
    /// Config option values in declared order; booleans are stored as `true` or `false`.
    pub values: Vec<(String, String)>,
    /// How the session started: `new`, `resume:<id>` or `load:<id>`.
    pub resumed: String,
    /// Working directory the session was created with.
    pub cwd: String,
    /// Current model of the legacy `models` field, changed by `session/set_model`.
    pub legacy_model: Option<String>,
}

impl Session {
    /// The stored value of config option `id`, if any.
    #[must_use]
    pub fn value(&self, id: &str) -> Option<&str> {
        self.values.iter().find(|(k, _)| k == id).map(|(_, v)| v.as_str())
    }
}

/// Builds the state a session starts with from the scenario's controls.
#[must_use]
pub fn new_session(scenario: &Scenario, resumed: &str, cwd: &str) -> Session {
    let controls = scenario.controls.as_ref();
    let mode = controls.and_then(|c| c.modes.as_ref()).map_or_default(|m| m.current.clone());
    let values = controls.map_or_default(|c| {
        c.config_options.iter().map(|o| (o.id.clone(), value_string(&o.current))).collect()
    });
    let legacy_model = controls.and_then(|c| c.legacy_models.as_ref()).map(|m| m.current.clone());
    Session { mode, values, resumed: resumed.to_owned(), cwd: cwd.to_owned(), legacy_model }
}

fn value_string(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Applies a `session/set_config_option` request to the stored session state.
pub fn apply_config(session: &mut Session, req: &SetSessionConfigOptionRequest) {
    let new_value = match &req.value {
        SessionConfigOptionValue::Boolean { value } => value.to_string(),
        SessionConfigOptionValue::ValueId { value } => value.to_string(),
        _ => return,
    };
    let id = req.config_id.to_string();
    match session.values.iter_mut().find(|(k, _)| *k == id) {
        Some(slot) => slot.1 = new_value,
        None => session.values.push((id, new_value)),
    }
}

/// Builds the full config option list of a session, in declared order.
#[must_use]
pub fn build_options(scenario: &Scenario, session: &Session) -> Vec<SessionConfigOption> {
    let Some(controls) = scenario.controls.as_ref() else {
        return Vec::new();
    };
    controls.config_options.iter().map(|spec| build_option(spec, session)).collect()
}

fn build_option(spec: &ConfigOptionSpec, session: &Session) -> SessionConfigOption {
    let current = session.value(&spec.id).unwrap_or_default();
    let kind = match spec.kind {
        ConfigKind::Select => {
            let options = if spec.options.iter().any(|c| c.group.is_some()) {
                SessionConfigSelectOptions::Grouped(group_choices(spec))
            } else {
                SessionConfigSelectOptions::Ungrouped(
                    spec.options
                        .iter()
                        .map(|c| SessionConfigSelectOption::new(c.value.clone(), c.name.clone()))
                        .collect(),
                )
            };
            SessionConfigKind::Select(SessionConfigSelect::new(current.to_owned(), options))
        }
        ConfigKind::Boolean => SessionConfigKind::Boolean(SessionConfigBoolean::new(current == "true")),
    };
    let mut option = SessionConfigOption::new(spec.id.clone(), spec.name.clone(), kind);
    if let Some(category) = &spec.category {
        option = option.category(category_of(category));
    }
    option
}

/// Groups select choices by their `group` id, keeping first-appearance order.
fn group_choices(spec: &ConfigOptionSpec) -> Vec<SessionConfigSelectGroup> {
    let mut groups: Vec<(String, Vec<SessionConfigSelectOption>)> = Vec::new();
    for choice in &spec.options {
        let group = choice.group.clone().unwrap_or_default();
        let option = SessionConfigSelectOption::new(choice.value.clone(), choice.name.clone());
        match groups.iter_mut().find(|(g, _)| *g == group) {
            Some((_, list)) => list.push(option),
            None => groups.push((group, vec![option])),
        }
    }
    groups
        .into_iter()
        .map(|(group, list)| {
            SessionConfigSelectGroup::new(SessionConfigGroupId::new(group.clone()), group, list)
        })
        .collect()
}

fn category_of(category: &str) -> SessionConfigOptionCategory {
    match category {
        "mode" => SessionConfigOptionCategory::Mode,
        "model" => SessionConfigOptionCategory::Model,
        "model_config" => SessionConfigOptionCategory::ModelConfig,
        other => SessionConfigOptionCategory::Other(other.to_owned()),
    }
}

/// The `session/new` response: modes and config options when the scenario declares them.
#[must_use]
pub fn new_session_response(id: &str, session: &Session, scenario: &Scenario) -> NewSessionResponse {
    let mut response = NewSessionResponse::new(SessionId::new(id.to_owned()));
    if let Some(modes) = modes_state(scenario, session) {
        response = response.modes(modes);
    }
    let options = build_options(scenario, session);
    if !options.is_empty() {
        response = response.config_options(options);
    }
    response
}

fn modes_state(scenario: &Scenario, session: &Session) -> Option<SessionModeState> {
    let modes = scenario.controls.as_ref()?.modes.as_ref()?;
    let available = modes.available.iter().map(|id| SessionMode::new(id.clone(), id.clone())).collect();
    Some(SessionModeState::new(session.mode.clone(), available))
}

/// The `session/set_config_option` response: the full option list after the change.
#[must_use]
pub fn config_response(scenario: &Scenario, session: &Session) -> SetSessionConfigOptionResponse {
    SetSessionConfigOptionResponse::new(build_options(scenario, session))
}

/// Placeholder values for one turn: block description, session id, start mode and cwd.
#[must_use]
pub fn turn_vars(session: Option<&Session>, session_id: &str, blocks: &[ContentBlock]) -> Vars {
    Vars {
        blocks: describe_blocks(blocks),
        session: session_id.to_owned(),
        resumed: session.map_or_default(|s| s.resumed.clone()),
        cwd: session.map_or_default(|s| s.cwd.clone()),
    }
}

/// The `[model=<v> mode=<v> effort=<v>]` suffix for `echo_state_in_reply`.
#[must_use]
pub fn echo_suffix(scenario: &Scenario, session: &Session) -> Option<String> {
    let controls = scenario.controls.as_ref()?;
    if !controls.echo_state_in_reply {
        return None;
    }
    let value = |id: &str| session.value(id).unwrap_or_default().to_owned();
    // A scenario without a `model` config option reports the legacy model instead.
    let model = session
        .value("model")
        .map(str::to_owned)
        .or_else(|| session.legacy_model.clone())
        .unwrap_or_default();
    Some(format!("[model={model} mode={} effort={}]", session.mode, value("effort")))
}

/// The `config_option_update` sent after each turn when `resend_every_turn` is set.
#[must_use]
pub fn state_update(scenario: &Scenario, session: &Session) -> Option<SessionUpdate> {
    let controls = scenario.controls.as_ref()?;
    if !controls.resend_every_turn {
        return None;
    }
    Some(SessionUpdate::ConfigOptionUpdate(ConfigOptionUpdate::new(build_options(scenario, session))))
}

/// The legacy `models` object of a `session/new` response, when the scenario declares `legacy_models`.
#[must_use]
pub fn legacy_models_json(scenario: &Scenario, session: &Session) -> Option<Value> {
    let models = scenario.controls.as_ref()?.legacy_models.as_ref()?;
    let available: Vec<Value> =
        models.available.iter().map(|m| json!({"modelId": m.id, "name": m.name})).collect();
    let current = session.legacy_model.clone().unwrap_or_else(|| models.current.clone());
    Some(json!({"currentModelId": current, "availableModels": available}))
}

/// A `session/new` response as raw JSON with the untyped `models` field added.
///
/// # Errors
/// Returns an internal error if the typed response cannot be serialised.
pub fn raw_new_session(
    response: &NewSessionResponse,
    scenario: &Scenario,
    session: &Session,
) -> Result<Value, Error> {
    let mut value = serde_json::to_value(response)?;
    if let (Some(models), Some(object)) = (legacy_models_json(scenario, session), value.as_object_mut()) {
        object.insert("models".to_owned(), models);
    }
    Ok(value)
}

/// Applies the untyped `session/set_model` to the stored session.
///
/// # Errors
/// Returns `invalid_params` for an unknown session or a model the scenario does not offer.
pub fn set_legacy_model(
    scenario: &Scenario,
    session: Option<&mut Session>,
    model_id: &str,
) -> Result<(), Error> {
    let known = scenario
        .controls
        .as_ref()
        .and_then(|c| c.legacy_models.as_ref())
        .is_some_and(|m| m.available.iter().any(|a| a.id == model_id));
    match session {
        Some(session) if known => {
            session.legacy_model = Some(model_id.to_owned());
            Ok(())
        }
        _ => Err(Error::invalid_params()),
    }
}
