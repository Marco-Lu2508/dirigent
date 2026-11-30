//! Agents as Dirigent knows them: what is configured and what each one can do.

use serde::{Deserialize, Serialize};

use crate::ids::AgentId;

/// The protocol Dirigent uses to drive an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentProtocol {
    /// Agent Client Protocol over stdio.
    Acp,
    /// Prime Agent's daemon protocol.
    Prime,
    /// Hermes Agent: ACP plus Hermes' own interfaces.
    Hermes,
    /// Pi and oh-my-pi JSONL RPC.
    PiRpc,
}

/// A configured agent as shown in the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentInfo {
    /// Stable identifier from the configuration.
    pub id: AgentId,
    /// Human-readable name.
    pub name: String,
    /// How Dirigent talks to it.
    pub protocol: AgentProtocol,
    /// Whether the agent's executable was found and passed its preflight check.
    pub available: bool,
    /// Optional one-line description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// What a running agent session supports. Capabilities an agent lacks are reported as `false`, never faked;
/// the UI hides or disables the matching controls.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)]
pub struct AgentCapabilities {
    /// The agent can reload an earlier session (`session/load` in ACP).
    pub load_session: bool,
    /// Prompts may contain images.
    pub image_prompts: bool,
    /// Prompts may embed file contents as resources.
    pub embedded_context: bool,
    /// A running turn can be cancelled.
    pub cancel: bool,
    /// The model can be switched mid-session.
    pub set_model: bool,
    /// Messages can be sent into a running turn.
    pub steer: bool,
}
