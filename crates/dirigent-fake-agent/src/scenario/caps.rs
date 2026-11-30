//! Spec types for the optional P1 session behaviour: capabilities, commands and replayed history.

use serde::Deserialize;

/// Agent capabilities a scenario can switch on. All default to `false`.
#[allow(clippy::struct_excessive_bools, reason = "one switch per advertised capability")]
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Capabilities {
    /// Advertises `promptCapabilities.image`.
    #[serde(default)]
    pub image: bool,
    /// Advertises `promptCapabilities.embeddedContext`.
    #[serde(default)]
    pub embedded_context: bool,
    /// Advertises `loadSession` and accepts `session/load`.
    #[serde(default)]
    pub load_session: bool,
    /// Advertises `sessionCapabilities.resume` and accepts `session/resume`.
    #[serde(default)]
    pub resume: bool,
}

/// A slash command announced with `available_commands_update`.
#[derive(Debug, Clone, Deserialize)]
pub struct CommandSpec {
    /// Command name without the slash.
    pub name: String,
    /// Human-readable description.
    pub description: String,
    /// Hint for the input that follows the command, if any.
    #[serde(default)]
    pub input_hint: Option<String>,
}

/// One entry of replayed history sent by `session/load`.
#[derive(Debug, Clone, Deserialize)]
pub struct HistoryEntry {
    /// `user` sends a user message chunk, `agent` an agent message chunk.
    pub role: HistoryRole,
    /// Text of the message.
    pub text: String,
}

/// Who wrote a history entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryRole {
    /// The user.
    User,
    /// The agent.
    Agent,
}
