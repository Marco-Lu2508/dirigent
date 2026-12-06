//! What an agent has installed (P4 PB15): packages, plugins, extensions, skills, prompts and MCP servers. The
//! inventory is a snapshot read from the agent's own files; Dirigent never writes these entries itself.

use serde::{Deserialize, Serialize};

/// Kind of an installed capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityKind {
    /// A package installed by the agent's package manager.
    Package,
    /// A plugin.
    Plugin,
    /// An extension.
    Extension,
    /// A skill (instructions the agent loads on demand).
    Skill,
    /// A saved prompt.
    Prompt,
    /// An MCP server entry in the agent's configuration.
    McpServer,
}

/// One installed capability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capability {
    /// Kind of the capability.
    pub kind: CapabilityKind,
    /// Name as the agent knows it.
    pub name: String,
    /// Version, when the agent records one.
    pub version: Option<String>,
    /// Where the entry was read from: a file path or a registry name.
    pub source: String,
    /// Whether the agent has it switched on.
    pub enabled: bool,
}

/// The capabilities of one agent at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityInventory {
    /// The agent the inventory belongs to.
    pub agent: String,
    /// When the snapshot was taken, as an RFC 3339 timestamp.
    pub captured_at: String,
    /// The capabilities found.
    pub items: Vec<Capability>,
}
