//! Pure logic of the personal assistants section (Dir7): validation of the create/edit draft, parsing of the
//! free-form options JSON and building of the upsert body for `POST /api/v1/assistants`. No DOM here; the view in
//! `assistants` and `tests/assistants_view.rs` run it natively.
//!
//! The server (`dirigent-server/src/assistants.rs`) is the authority: it refuses an empty name and otherwise stores
//! the options value as given. This module mirrors the name rule on the client so the form can refuse junk before
//! it is sent, and it parses the options text so a typo is reported inline instead of as a server round-trip.

use dirigent_protocol::api::{AssistantUpsertRequest, PersonalAssistant};
use dirigent_types::AgentId;

/// Longest assistant name the form accepts, in characters. Mirrors `NAME_MAX_CHARS` in `logic`; the server only
/// requires a non-empty name, so this cap is a client convenience, not a protocol rule.
pub const ASSISTANT_NAME_MAX_CHARS: usize = 120;

/// The assistant form as typed by the user.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AssistantDraft {
    /// Display name.
    pub name: String,
    /// Agent the assistant runs on (an `AgentId` string from the configured agents).
    pub agent_id: String,
    /// Agent options as free-form JSON text; empty means no options.
    pub options_text: String,
    /// Standing instructions sent as hidden context with every new session.
    pub standing_instructions: String,
}

impl AssistantDraft {
    /// Fills the form from a stored assistant: the options value is pretty-printed, `None` becomes empty text.
    #[must_use]
    pub fn from_assistant(assistant: &PersonalAssistant) -> Self {
        Self {
            name: assistant.name.clone(),
            agent_id: assistant.agent_id.as_str().to_owned(),
            options_text: assistant
                .options
                .as_ref()
                .map_or_else(String::new, |value| serde_json::to_string_pretty(value).unwrap_or_default()),
            standing_instructions: assistant.standing_instructions.clone().unwrap_or_default(),
        }
    }
}

/// Why an assistant draft is refused on the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssistantError {
    /// The name is empty after trimming.
    NameEmpty,
    /// The name is longer than [`ASSISTANT_NAME_MAX_CHARS`].
    NameTooLong,
    /// No agent is chosen.
    AgentMissing,
    /// The options text is not valid JSON; the message carries the parser's position summary.
    OptionsJson(String),
}

impl AssistantError {
    /// Inline message for the field, naming the offending value class without echoing user secrets.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::NameEmpty => "The name must not be empty.".to_owned(),
            Self::NameTooLong => {
                format!("The name must be at most {ASSISTANT_NAME_MAX_CHARS} characters.")
            }
            Self::AgentMissing => "Choose an agent.".to_owned(),
            Self::OptionsJson(detail) => format!("The options are not valid JSON: {detail}"),
        }
    }
}

/// Parses the options text field. Empty (or whitespace-only) text means no options (`None`); otherwise the text
/// must parse as one JSON value.
///
/// # Errors
///
/// Returns [`AssistantError::OptionsJson`] with the parser's message when the text is not valid JSON.
pub fn parse_options(text: &str) -> Result<Option<serde_json::Value>, AssistantError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    serde_json::from_str(trimmed).map(Some).map_err(|err| AssistantError::OptionsJson(err.to_string()))
}

/// Checks the draft and builds the upsert body. `id` is `None` for a create and the stored id for an edit; the
/// server assigns the id on create and returns the full list, which the view adopts.
///
/// # Errors
///
/// Returns the first [`AssistantError`] the draft breaks: name, then agent, then options JSON.
pub fn upsert_body(
    id: Option<&str>,
    draft: &AssistantDraft,
) -> Result<AssistantUpsertRequest, AssistantError> {
    let name = draft.name.trim();
    if name.is_empty() {
        return Err(AssistantError::NameEmpty);
    }
    if name.chars().count() > ASSISTANT_NAME_MAX_CHARS {
        return Err(AssistantError::NameTooLong);
    }
    let agent_id = draft.agent_id.trim();
    if agent_id.is_empty() {
        return Err(AssistantError::AgentMissing);
    }
    let options = parse_options(&draft.options_text)?;
    let instructions = draft.standing_instructions.trim();
    Ok(AssistantUpsertRequest {
        id: id.filter(|existing| !existing.is_empty()).map(ToOwned::to_owned),
        name: name.to_owned(),
        agent_id: AgentId::new(agent_id),
        options,
        standing_instructions: (!instructions.is_empty()).then(|| instructions.to_owned()),
    })
}

/// The agent choices offered by the selector: every configured agent, available ones first in their configured
/// order, then unavailable ones (an assistant may name an agent that is not installed right now; the server stores
/// it, and starting a session from it is a separate, honest failure). Returns `(id, label)` pairs; the label adds
/// an unavailable marker so the choice is never silently broken.
#[must_use]
pub fn agent_choices<'a>(
    agents: impl IntoIterator<Item = (&'a str, &'a str, bool)>,
) -> Vec<(String, String)> {
    let mut available = Vec::new();
    let mut unavailable = Vec::new();
    for (id, name, is_available) in agents {
        if is_available {
            available.push((id.to_owned(), name.to_owned()));
        } else {
            unavailable.push((id.to_owned(), format!("{name} (unavailable)")));
        }
    }
    available.extend(unavailable);
    available
}

/// The empty-list text of the assistants section, honest about there being nothing stored yet.
#[must_use]
pub fn empty_text() -> &'static str {
    "No personal assistants yet. Create one below."
}
