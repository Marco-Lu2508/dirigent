//! Scenario file format: serde types and prompt matching.

mod caps;
mod controls_spec;
pub mod grandchild;
mod steps_spec;

pub use caps::*;
pub use controls_spec::*;
pub use grandchild::Grandchild;
pub use steps_spec::*;

use std::path::PathBuf;

use agent_client_protocol::v1::schema::{SessionUpdate, StopReason};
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
    /// Optional P1 capabilities advertised at `initialize`.
    #[serde(default)]
    pub capabilities: Capabilities,
    /// Commands sent as `available_commands_update` after `session/new`, `session/resume` and `session/load`.
    #[serde(default)]
    pub commands: Vec<CommandSpec>,
    /// History replayed by `session/load` before its response.
    #[serde(default)]
    pub history: Vec<HistoryEntry>,
    /// When `true`, `session/resume` fails with a JSON-RPC error.
    #[serde(default)]
    pub fail_resume: bool,
    /// Title sent as `session_info_update` after `session/new`.
    #[serde(default)]
    pub title: Option<String>,
    /// Authentication methods, required state and logout support.
    #[serde(default)]
    pub auth: Option<crate::login::AuthSpec>,
    /// Modes, config options and legacy models returned by `session/new`.
    #[serde(default)]
    pub controls: Option<ControlsSpec>,
    /// Delay before `initialize` answers, in milliseconds.
    #[serde(default)]
    pub initialize_delay_ms: u64,
    /// When `true`, the process exits with code 1 before reading any request.
    #[serde(default)]
    pub crash_on_start: bool,
    /// When set, the agent advertises `loadSession` and answers `session/load` by replaying the entry that matches
    /// this text (its updates, before the response). `None`: `session/load` is not supported.
    #[serde(default)]
    pub load_replay: Option<String>,
    /// When set, `initialize` starts a child process that outlives the probe (see [`Grandchild`]).
    #[serde(default)]
    pub grandchild: Option<Grandchild>,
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
    /// Asks the client to write a file and streams the outcome as a message.
    WriteFile(WriteFileSpec),
    /// Sends a `subagent_message` update (ACP `_meta.dirigent`): a message between the
    /// main agent and one of its sub-agents.
    SubagentMessage(SubagentMessageSpec),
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
    /// Sends a `usage_update` with token numbers and an optional cost.
    Usage(UsageSpec),
    /// Sends `available_commands_update` in the middle of a turn.
    Commands(Vec<CommandSpec>),
    /// Sends `compaction_update` frames; only when the client advertised `session.compaction`.
    Compaction(CompactionSpec),
    /// Sends a `session_info_update` with a new title.
    Title(String),
    /// Sends a `user_message_chunk` with the given text.
    UserChunk(String),
}

impl Scenario {
    /// The built-in scenario used when no script is given: echo the prompt as one message.
    #[must_use]
    pub fn echo() -> Self {
        Self {
            chunk_delay_ms: DEFAULT_CHUNK_DELAY_MS,
            capabilities: Capabilities::default(),
            commands: Vec::new(),
            history: Vec::new(),
            fail_resume: false,
            title: None,
            auth: None,
            controls: None,
            initialize_delay_ms: 0,
            crash_on_start: false,
            load_replay: None,
            grandchild: None,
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
        let mut de = serde_json::Deserializer::from_str(&text);
        serde_path_to_error::deserialize(&mut de).map_err(|error| {
            anyhow::anyhow!(
                "parsing scenario {}: field `{}`: {}",
                path.display(),
                error.path(),
                error.inner()
            )
        })
    }

    /// Returns the first entry whose `match` is a substring of `prompt`, or one without `match`.
    #[must_use]
    pub fn select(&self, prompt: &str) -> Option<&PromptEntry> {
        self.prompts
            .iter()
            .find(|entry| entry.match_text.as_deref().is_none_or(|needle| prompt.contains(needle)))
    }
}
