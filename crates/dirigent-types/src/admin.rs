//! Agent-owned state served through `AgentDriver::agent_request` and the `/api/v1/admin/*` routes: profiles,
//! skills, memory, the model inventory (Hermes first), saved sessions and factory runs (Prime first).
//! Every write goes through the agent's own interface; Dirigent never edits an agent's files.

use serde::{Deserialize, Serialize};

/// A named configuration profile of an agent (Hermes profiles).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentProfile {
    /// Name, passed as `CreateSessionRequest::profile`.
    pub name: String,
    /// The profile used when none is named.
    #[serde(default)]
    pub is_default: bool,
    /// Description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Its default model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// A skill as lists show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillSummary {
    /// Identifier (Hermes: `<category>/<name>`).
    pub id: String,
    /// Name.
    pub name: String,
    /// Category.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Whether the agent uses it.
    pub enabled: bool,
    /// Locked against edits by the agent itself.
    #[serde(default)]
    pub locked: bool,
}

/// A skill's document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillDocument {
    /// Identifier.
    pub id: String,
    /// Markdown source (`SKILL.md`).
    pub content: String,
}

/// Which memory an entry belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryScope {
    /// What the agent noted for itself (Hermes `MEMORY.md`).
    Agent,
    /// What the agent knows about the user (Hermes `USER.md`).
    User,
    /// A scope this build does not know.
    #[serde(other)]
    Other,
}

/// One memory entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryEntry {
    /// Identifier the agent gave it; stale after an edit by someone else (the agent answers with a conflict).
    pub id: String,
    /// Which memory.
    pub scope: MemoryScope,
    /// Text.
    pub text: String,
}

/// The size budget of one memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryLimit {
    /// Which memory.
    pub scope: MemoryScope,
    /// Characters used.
    pub used_chars: u64,
    /// Characters allowed.
    pub max_chars: u64,
}

/// The agent's memory.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemorySnapshot {
    /// Entries, in the agent's order.
    pub entries: Vec<MemoryEntry>,
    /// Budgets per memory.
    pub limits: Vec<MemoryLimit>,
}

/// The agent's providers and models with their sign-in state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelCatalog {
    /// Providers.
    pub providers: Vec<ModelProvider>,
}

/// One provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelProvider {
    /// Identifier.
    pub id: String,
    /// Name.
    pub name: String,
    /// Whether the agent holds credentials for it.
    pub authenticated: bool,
    /// Its models.
    #[serde(default)]
    pub models: Vec<ModelEntry>,
}

/// One model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelEntry {
    /// Identifier as the agent accepts it.
    pub id: String,
    /// Name.
    pub name: String,
    /// Context window in tokens, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
}

/// A session the agent saved and can resume (Prime saved sessions).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSession {
    /// Path of the file, passed back as `AgentBinding::resume_path`.
    pub path: String,
    /// The agent's session id.
    pub id: String,
    /// Working directory.
    pub cwd: String,
    /// Name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Last change, milliseconds since the Unix epoch.
    pub modified_at_ms: i64,
    /// Messages in it.
    #[serde(default)]
    pub message_count: u64,
    /// Start of the first message.
    #[serde(default)]
    pub first_message: String,
    /// The session it was forked from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_path: Option<String>,
}

/// One page of saved sessions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedSessionPage {
    /// Sessions, newest first.
    pub sessions: Vec<SavedSession>,
    /// Cursor of the next page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// One factory run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactoryRun {
    /// Identifier.
    pub id: String,
    /// Name.
    pub name: String,
    /// Status as the agent words it.
    pub status: String,
}

/// The factory's state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FactoryOverview {
    /// Runs.
    pub runs: Vec<FactoryRun>,
    /// Number of specs.
    pub spec_count: u32,
}
