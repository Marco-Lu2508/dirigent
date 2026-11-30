//! What Dirigent knows about a historical session without loading its transcript.

use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use dirigent_types::AgentId;
use serde::{Deserialize, Serialize};

/// Identifies one session across all agents: the agent plus that agent's own session id.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SessionKey {
    /// The agent whose store holds the session, for example `claude-code`.
    pub agent_id: AgentId,
    /// The session id in the agent's own terms (what its resume command accepts).
    pub native_id: String,
}

impl SessionKey {
    /// Builds a key.
    pub fn new(agent_id: impl Into<AgentId>, native_id: impl Into<String>) -> Self {
        Self { agent_id: agent_id.into(), native_id: native_id.into() }
    }
}

/// `agent_id:native_id`, the form used as index and catalog key. Agent ids never contain `:`, so the first
/// colon splits it again.
impl fmt::Display for SessionKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.agent_id, self.native_id)
    }
}

impl FromStr for SessionKey {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.split_once(':') {
            Some((agent, native)) if !agent.is_empty() && !native.is_empty() => Ok(Self::new(agent, native)),
            _ => Err(format!("not a session key: {value}")),
        }
    }
}

/// Where a session lives in its agent's store: a file, or a record inside a file (a database row).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SourceLocation {
    /// The file that holds the session (the transcript file, or the database file).
    pub path: PathBuf,
    /// The record inside `path` for stores that keep many sessions in one file; `None` for one file per session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
}

impl SourceLocation {
    /// A session that is a whole file.
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into(), entry: None }
    }

    /// A session that is one record of a shared file.
    pub fn entry(path: impl Into<PathBuf>, entry: impl Into<String>) -> Self {
        Self { path: path.into(), entry: Some(entry.into()) }
    }

    /// The file part.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// A cheap fingerprint of a session's data: if it is unchanged, the session is unchanged.
///
/// For a file: `len` is its size in bytes and `modified_ms` its modification time. For a database record: `len`
/// is its message count and `modified_ms` the newest change time the record carries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SourceStamp {
    /// Size or count, see the type documentation.
    pub len: u64,
    /// Last change, milliseconds since the Unix epoch.
    pub modified_ms: i64,
}

/// Tokens a session used, as the agent recorded them. Reasoning tokens count as output.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    /// Prompt tokens that were not read from a cache.
    pub input_tokens: u64,
    /// Generated tokens.
    pub output_tokens: u64,
    /// Prompt tokens read from the provider's prompt cache.
    pub cache_read_tokens: u64,
    /// Prompt tokens written to the provider's prompt cache.
    pub cache_write_tokens: u64,
}

impl TokenUsage {
    /// Every counted token.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.input_tokens
            .saturating_add(self.output_tokens)
            .saturating_add(self.cache_read_tokens)
            .saturating_add(self.cache_write_tokens)
    }

    /// Adds `other` field by field, saturating.
    pub fn add(&mut self, other: &TokenUsage) {
        self.input_tokens = self.input_tokens.saturating_add(other.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(other.output_tokens);
        self.cache_read_tokens = self.cache_read_tokens.saturating_add(other.cache_read_tokens);
        self.cache_write_tokens = self.cache_write_tokens.saturating_add(other.cache_write_tokens);
    }
}

/// Summary of one historical session: what lists, filters and the search index need.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMeta {
    /// Agent and native id.
    pub key: SessionKey,
    /// The title the agent or the user gave the session, else the start of the first prompt (at most 100
    /// characters). `None` when neither exists.
    pub title: Option<String>,
    /// Working directory the agent recorded, as written (not canonicalised).
    pub cwd: Option<String>,
    /// Git branch the agent recorded at the start of the session.
    pub git_branch: Option<String>,
    /// Every model the session used, in order of first use, without duplicates.
    pub models: Vec<String>,
    /// First activity, milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// Last activity, milliseconds since the Unix epoch. Falls back to the file's modification time.
    pub updated_at_ms: i64,
    /// User and agent messages in the transcript (tool calls, thoughts and notices excluded).
    pub message_count: u32,
    /// Token usage over the whole session, each model request counted once.
    pub usage: TokenUsage,
    /// For a sub-agent's session, the session that started it.
    pub parent: Option<SessionKey>,
    /// Where the session lives.
    pub location: SourceLocation,
    /// The stamp of `location` when this summary was read.
    pub stamp: SourceStamp,
}

impl SessionMeta {
    /// The most recently used model.
    #[must_use]
    pub fn model(&self) -> Option<&str> {
        self.models.last().map(String::as_str)
    }

    /// Records a model, keeping first-use order and skipping duplicates and blanks.
    pub fn push_model(&mut self, model: &str) {
        push_unique_model(&mut self.models, model);
    }
}

/// Appends `model` to `models` unless it is blank or already listed (see [`SessionMeta::models`]).
pub fn push_unique_model(models: &mut Vec<String>, model: &str) {
    let model = model.trim();
    if !model.is_empty() && !models.iter().any(|known| known == model) {
        models.push(model.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip_through_their_display_form() {
        let key = SessionKey::new("claude-code", "a:b");
        assert_eq!(key.to_string(), "claude-code:a:b");
        assert_eq!("claude-code:a:b".parse::<SessionKey>().unwrap(), key);
        assert!("no-colon".parse::<SessionKey>().is_err());
        assert!(":x".parse::<SessionKey>().is_err());
    }

    #[test]
    fn usage_adds_and_totals_without_overflow() {
        let mut a =
            TokenUsage { input_tokens: 1, output_tokens: 2, cache_read_tokens: 3, cache_write_tokens: 4 };
        a.add(&TokenUsage { input_tokens: u64::MAX, ..TokenUsage::default() });
        assert_eq!(a.input_tokens, u64::MAX);
        assert_eq!(a.total(), u64::MAX);
    }
}
