//! Bodies of the personal-assistant routes: server-stored named setups (name, agent,
//! options, standing instructions) a user can start a session from. The workbench
//! composer has no @-mention tabs today (mentions are session-to-session links), so
//! assistants surface here as an API; wiring them into a composer picker is follow-up
//! work and intentionally not faked.

use dirigent_types::AgentId;
use serde::{Deserialize, Serialize};

/// One personal assistant as stored by the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalAssistant {
    /// Stable identifier (assigned by the server on create).
    pub id: String,
    /// Display name.
    pub name: String,
    /// Agent the assistant runs on.
    pub agent_id: AgentId,
    /// Agent options as the composer would set them (model, reasoning, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<serde_json::Value>,
    /// Standing instructions sent as hidden context with every new session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standing_instructions: Option<String>,
}

/// Body of [`crate::routes::ASSISTANTS`] (list/create) and [`crate::routes::ASSISTANT_DELETE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantUpsertRequest {
    /// Assistant id to update; `None` (or empty) creates a new one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Display name.
    pub name: String,
    /// Agent the assistant runs on.
    pub agent_id: AgentId,
    /// Agent options as the composer would set them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<serde_json::Value>,
    /// Standing instructions sent as hidden context with every new session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standing_instructions: Option<String>,
}

/// Response of [`crate::routes::ASSISTANTS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantList {
    /// All stored assistants, ordered by name.
    pub assistants: Vec<PersonalAssistant>,
}

/// Body of [`crate::routes::ASSISTANT_DELETE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantDeleteRequest {
    /// Assistant to delete.
    pub id: String,
}
