//! Scenario file format: serde types and prompt matching.

use std::path::PathBuf;

use agent_client_protocol::v1::schema::{
    PermissionOptionKind, PlanEntryPriority, PlanEntryStatus, SessionUpdate, StopReason, ToolCallStatus,
    ToolKind,
};
use anyhow::Context;
use serde::Deserialize;

/// Default delay between streamed message chunks.
const DEFAULT_CHUNK_DELAY_MS: u64 = 5;

fn default_chunk_delay() -> u64 {
    DEFAULT_CHUNK_DELAY_MS
}

/// A whole scenario file: streaming delay plus prompt entries tried in order.
#[derive(Debug, Clone, Deserialize)]
pub struct Scenario {
    /// Delay between streamed message chunks, in milliseconds.
    #[serde(default = "default_chunk_delay")]
    pub chunk_delay_ms: u64,
    /// Prompt entries. The first entry whose `match` fits the prompt wins.
    #[serde(default)]
    pub prompts: Vec<PromptEntry>,
    /// When set, the agent advertises `loadSession` and answers `session/load` by replaying the entry that matches
    /// this text (its updates, before the response). `None`: `session/load` is not supported.
    #[serde(default)]
    pub load_replay: Option<String>,
    /// Milliseconds the agent waits before it answers `initialize` (a slow start-up, as Hermes has).
    #[serde(default)]
    pub initialize_delay_ms: u64,
}

/// One prompt entry: an optional substring matcher and the steps to run.
#[derive(Debug, Clone, Deserialize)]
pub struct PromptEntry {
    /// Substring of the prompt text; `None` matches every prompt.
    #[serde(default, rename = "match")]
    pub match_text: Option<String>,
    /// Steps executed in order for a matching prompt turn.
    pub steps: Vec<Step>,
}

/// A single scripted step inside a prompt turn.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// Streams text as an agent message, split into chunks on spaces.
    Message(String),
    /// Streams text as an agent thought, split into chunks on spaces.
    Thought(String),
    /// Announces a new tool call.
    ToolCall(ToolCallSpec),
    /// Updates an existing tool call.
    ToolUpdate(ToolUpdateSpec),
    /// Sends the full plan.
    Plan(Vec<PlanEntrySpec>),
    /// Asks the client for permission and waits for the answer.
    Permission(PermissionSpec),
    /// Asks the client to read a file and streams the result as a message.
    ReadFile(PathBuf),
    /// Waits for the given number of milliseconds (cancellable).
    SleepMs(u64),
    /// Exits the process with the given code.
    Crash(i32),
    /// Ends the turn with the given stop reason.
    End(StopReason),
    /// Fails the `session/prompt` request with a JSON-RPC error carrying this message.
    Fail(String),
    /// Sends a session update written verbatim in ACP JSON, for example chunks with `_meta`.
    Update(Box<SessionUpdate>),
    /// Asks the client for structured input with `elicitation/create` when it advertised `elicitation.form`;
    /// otherwise runs `fallback` (a permission request), as Hermes does.
    Elicitation(ElicitationSpec),
}

/// A structured question sent with `elicitation/create`, plus the permission used without form support.
#[derive(Debug, Clone, Deserialize)]
pub struct ElicitationSpec {
    /// Question shown to the user.
    pub message: String,
    /// Allowed answers; empty means free text.
    #[serde(default)]
    pub choices: Vec<String>,
    /// Permission request used when the client does not support elicitation forms.
    pub fallback: PermissionSpec,
}

/// A tool call announcement.
#[derive(Debug, Clone, Deserialize)]
pub struct ToolCallSpec {
    /// Tool call identifier, unique within the session.
    pub id: String,
    /// Human-readable title.
    pub title: String,
    /// Tool category; defaults to `other`.
    #[serde(default)]
    pub kind: ToolKind,
    /// Initial status; defaults to `pending`.
    #[serde(default)]
    pub status: ToolCallStatus,
}

/// A tool call update. Absent fields are left unchanged.
#[derive(Debug, Clone, Deserialize)]
pub struct ToolUpdateSpec {
    /// Identifier of the tool call being updated.
    pub id: String,
    /// New status, if any.
    #[serde(default)]
    pub status: Option<ToolCallStatus>,
    /// Text content to attach, if any.
    #[serde(default)]
    pub text: Option<String>,
    /// File diff to attach, if any.
    #[serde(default)]
    pub diff: Option<DiffSpec>,
}

/// A file diff attached to a tool call update.
#[derive(Debug, Clone, Deserialize)]
pub struct DiffSpec {
    /// Absolute path of the modified file.
    pub path: PathBuf,
    /// Previous content; `null` for new files.
    #[serde(default)]
    pub old_text: Option<String>,
    /// New content.
    pub new_text: String,
}

/// One entry of a plan.
#[derive(Debug, Clone, Deserialize)]
pub struct PlanEntrySpec {
    /// Task description.
    pub content: String,
    /// Relative importance.
    pub priority: PlanEntryPriority,
    /// Current status.
    pub status: PlanEntryStatus,
}

/// A permission request to the client.
#[derive(Debug, Clone, Deserialize)]
pub struct PermissionSpec {
    /// Tool call the permission is about.
    pub tool_call_id: String,
    /// Title shown to the user.
    pub title: String,
    /// Options offered to the user.
    pub options: Vec<PermissionOptionSpec>,
    /// Stop reason to end the turn with when a reject option is chosen.
    /// `None` means the scenario continues after a rejection.
    #[serde(default)]
    pub on_reject: Option<StopReason>,
}

/// One option of a permission request.
#[derive(Debug, Clone, Deserialize)]
pub struct PermissionOptionSpec {
    /// Option identifier returned by the client.
    pub id: String,
    /// Label shown to the user.
    pub name: String,
    /// Kind of option.
    pub kind: PermissionOptionKind,
}

impl Scenario {
    /// The built-in scenario used when no script is given: echo the prompt as one message.
    #[must_use]
    pub fn echo() -> Self {
        Self {
            chunk_delay_ms: DEFAULT_CHUNK_DELAY_MS,
            load_replay: None,
            initialize_delay_ms: 0,
            prompts: vec![PromptEntry {
                match_text: None,
                steps: vec![Step::Message(String::from("{prompt}"))],
            }],
        }
    }

    /// Loads and parses a scenario file.
    ///
    /// # Errors
    /// Returns an error if the file cannot be read or is not a valid scenario.
    pub fn load(path: &std::path::Path) -> anyhow::Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading scenario {}", path.display()))?;
        serde_json::from_str(&text).with_context(|| format!("parsing scenario {}", path.display()))
    }

    /// Returns the first entry whose `match` is a substring of `prompt`, or one without `match`.
    #[must_use]
    pub fn select(&self, prompt: &str) -> Option<&PromptEntry> {
        self.prompts
            .iter()
            .find(|entry| entry.match_text.as_deref().is_none_or(|needle| prompt.contains(needle)))
    }
}
