//! Session controls: the model, reasoning, mode and other pickers an agent reports for a session.
//!
//! One normalised list for every source (ACP config options, ACP modes, the legacy model list, a native
//! driver's own settings). Set through `SessionCommand::SetControl`; a value outside `choices` is rejected
//! before anything reaches the agent. No reported controls means no pickers: Dirigent never invents a list.

use serde::{Deserialize, Serialize};

/// The latest controls of a session, in display order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionControls {
    /// The controls.
    pub options: Vec<ControlOption>,
}

impl SessionControls {
    /// The control with this id, if any.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&ControlOption> {
        self.options.iter().find(|option| option.id == id)
    }
}

/// One control.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlOption {
    /// Identifier, sent back in `SetControl`.
    pub id: String,
    /// Label.
    pub name: String,
    /// Help text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Where the UI places it.
    pub kind: ControlKind,
    /// How the driver reads and sets it.
    pub source: ControlSource,
    /// Current value.
    pub value: ControlValue,
    /// Allowed values of a select; empty for toggles.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<ControlChoice>,
}

/// Where the UI places a control. Derived from the agent's category or, without one, from the id; UX only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlKind {
    /// The model.
    Model,
    /// Reasoning effort or thinking level.
    Reasoning,
    /// Agent mode (edit approval policy, plan mode).
    Mode,
    /// Speed or service tier.
    Speed,
    /// Another setting of the model.
    ModelSetting,
    /// Anything else, shown under "More"; also any kind this build does not know.
    #[serde(other)]
    Other,
}

/// How the driver reads and sets a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlSource {
    /// ACP `configOptions`, set with `session/set_config_option`.
    ConfigOption,
    /// ACP `modes`, set with `session/set_mode`.
    Mode,
    /// The untyped legacy `models` list, set with `session/set_model`.
    LegacyModel,
    /// The driver's own protocol (Prime `set_model`, `set_thinking_level`).
    Native,
    /// A source this build does not know; such a control is shown read-only.
    #[serde(other)]
    Other,
}

/// A control's value: `{"select": "<choice value>"}` or `{"toggle": true}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlValue {
    /// One of the choices.
    Select(String),
    /// On or off.
    Toggle(bool),
}

/// One allowed value of a select control.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlChoice {
    /// The value.
    pub value: String,
    /// Label.
    pub name: String,
    /// Help text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Group heading, for example the model's provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}
