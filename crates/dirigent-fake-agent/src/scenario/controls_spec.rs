//! Spec types for session controls: modes, config options and the legacy `models` field.

use serde::Deserialize;

/// Modes and configuration offered by the agent.
#[derive(Debug, Clone, Deserialize)]
pub struct ControlsSpec {
    /// Session modes, if any.
    #[serde(default)]
    pub modes: Option<ModesSpec>,
    /// Config options returned by `session/new`, in declared order.
    #[serde(default)]
    pub config_options: Vec<ConfigOptionSpec>,
    /// Untyped legacy `models` field returned by `session/new`.
    #[serde(default)]
    pub legacy_models: Option<LegacyModelsSpec>,
    /// Sends a `config_option_update` after each turn.
    #[serde(default)]
    pub resend_every_turn: bool,
    /// Appends `[model=<v> mode=<v> effort=<v>]` to every agent message.
    #[serde(default)]
    pub echo_state_in_reply: bool,
    /// File that receives the method of every `session/set_*` request, one per line, before it is handled.
    #[serde(default)]
    pub request_log: Option<std::path::PathBuf>,
}

/// Session modes with the current one.
#[derive(Debug, Clone, Deserialize)]
pub struct ModesSpec {
    /// Current mode id.
    pub current: String,
    /// Available mode ids.
    pub available: Vec<String>,
}

/// One config option.
#[derive(Debug, Clone, Deserialize)]
pub struct ConfigOptionSpec {
    /// Option id, for example `model`.
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// Category: `model`, `mode`, `thought_level` or another string.
    #[serde(default)]
    pub category: Option<String>,
    /// `select` or `boolean`.
    pub kind: ConfigKind,
    /// Current value: a string for `select`, `true`/`false` for `boolean`.
    pub current: serde_json::Value,
    /// Choices of a `select` option.
    #[serde(default)]
    pub options: Vec<ConfigChoiceSpec>,
}

/// Kind of a config option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConfigKind {
    /// Single value chosen from `options`.
    Select,
    /// On/off toggle.
    Boolean,
}

/// One choice of a select config option.
#[derive(Debug, Clone, Deserialize)]
pub struct ConfigChoiceSpec {
    /// Value sent by `set_config_option`.
    pub value: String,
    /// Label shown to the user.
    pub name: String,
    /// Group id, if the choice belongs to a group.
    #[serde(default)]
    pub group: Option<String>,
}

/// Legacy `models` field: current model and available models.
#[derive(Debug, Clone, Deserialize)]
pub struct LegacyModelsSpec {
    /// Current model id.
    pub current: String,
    /// Available models.
    pub available: Vec<ModelSpec>,
}

/// One legacy model.
#[derive(Debug, Clone, Deserialize)]
pub struct ModelSpec {
    /// Model id.
    pub id: String,
    /// Model name.
    pub name: String,
}
