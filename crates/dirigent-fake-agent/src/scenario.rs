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
            capabilities: Capabilities::default(),
            commands: Vec::new(),
            history: Vec::new(),
            fail_resume: false,
            title: None,
            auth: None,
            controls: None,
            initialize_delay_ms: 0,
            crash_on_start: false,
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
            anyhow::anyhow!("parsing scenario {}: field `{}`: {}", path.display(), error.path(), error.inner())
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


/// Agent capabilities a scenario can switch on. All default to `false`.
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

/// Status of a compaction step.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactionState {
    /// Compaction has started.
    InProgress,
    /// Compaction finished.
    Completed,
    /// Compaction failed.
    Failed,
}

/// Token usage numbers sent as `usage_update`.
#[derive(Debug, Clone, Deserialize)]
pub struct UsageSpec {
    /// Tokens used so far.
    pub used: u64,
    /// Context window size in tokens.
    pub size: u64,
    /// Optional cost; the `cost` key is omitted from the update when absent.
    #[serde(default)]
    pub cost: Option<CostSpec>,
}

/// A cost in a currency.
#[derive(Debug, Clone, Deserialize)]
pub struct CostSpec {
    /// Amount of money.
    pub amount: f64,
    /// Currency code.
    pub currency: String,
}

/// A context compaction sent as `compaction_update` frames.
#[derive(Debug, Clone, Deserialize)]
pub struct CompactionSpec {
    /// Agent-owned compaction id.
    pub id: String,
    /// Status of this step.
    pub status: CompactionState,
    /// Summary text, sent with the final frame.
    #[serde(default)]
    pub summary: Option<String>,
}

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
