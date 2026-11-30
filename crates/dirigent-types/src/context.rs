//! Context usage, token counts and the agent's slash commands.

use serde::{Deserialize, Serialize};

/// Tokens a session or a turn used, as the agent recorded them. Reasoning tokens count as output.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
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

/// A cost in millionths of a currency unit, so the events that carry it stay `Eq`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageCost {
    /// Amount in millionths (1.25 USD is `1_250_000`).
    pub amount_micros: i64,
    /// ISO 4217 code as the agent reported it, for example `USD`.
    pub currency: String,
}

/// How full the agent's context window is. Only what the agent reports; Dirigent never estimates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextUsage {
    /// Tokens in the context now.
    pub used: u64,
    /// Size of the context window.
    pub size: u64,
    /// Cumulative cost of the session, if reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<UsageCost>,
    /// Token counts of the last turn, if reported (ACP `PromptResponse.usage`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_turn: Option<TokenUsage>,
}

/// One slash command the agent advertises.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentCommandInfo {
    /// Name without the leading `/`.
    pub name: String,
    /// What it does.
    #[serde(default)]
    pub description: String,
    /// Hint for the argument, if it takes one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_hint: Option<String>,
}

/// Command names that compact the context when an agent advertises one of them.
pub const COMPACTION_COMMANDS: &[&str] = &["compact"];

/// The advertised command that compacts the context, if any: a name in [`COMPACTION_COMMANDS`], compared
/// case-insensitively and without a leading `/`.
#[must_use]
pub fn compaction_command(commands: &[AgentCommandInfo]) -> Option<&AgentCommandInfo> {
    commands.iter().find(|command| {
        let name = command.name.trim_start_matches('/');
        COMPACTION_COMMANDS.iter().any(|known| known.eq_ignore_ascii_case(name))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(name: &str) -> AgentCommandInfo {
        AgentCommandInfo { name: name.into(), description: String::new(), input_hint: None }
    }

    #[test]
    fn compaction_command_matches_case_and_slash_insensitively() {
        for name in ["compact", "Compact", "/compact"] {
            let commands = [command("review"), command(name)];
            assert_eq!(compaction_command(&commands).map(|c| c.name.as_str()), Some(name));
        }
        assert_eq!(compaction_command(&[command("compactor")]), None);
        assert_eq!(compaction_command(&[]), None);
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
