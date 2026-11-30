//! Item payloads added in P1: context compactions and questions from the agent.

use serde::{Deserialize, Serialize};

use crate::ids::{CompactionId, QuestionId};

/// Progress of a context compaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactionStatus {
    /// The agent is compacting.
    InProgress,
    /// Done; `summary` holds what replaced the earlier context, if the agent shared it.
    Completed,
    /// Failed; `error` says why.
    Failed,
    /// Aborted before it finished.
    Cancelled,
    /// A status this build does not know.
    #[serde(other)]
    Other,
}

/// Why a compaction started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactionReason {
    /// The user asked for it.
    Manual,
    /// The context reached the agent's threshold.
    Threshold,
    /// The context overflowed the model's window.
    Overflow,
    /// Any other reason, as the agent named it.
    #[serde(untagged)]
    Other(String),
}

/// One context compaction, shown as a divider in the transcript. A second `ItemAdded` with the same id
/// replaces the first in place, so a compaction starts as `InProgress` and is later completed where it began.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compaction {
    /// Identifier, unique within the session.
    pub id: CompactionId,
    /// Progress.
    pub status: CompactionStatus,
    /// Why it started, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<CompactionReason>,
    /// The summary that replaced the earlier context.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Tokens in the context before the compaction, if reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens_before: Option<u64>,
    /// Why it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// For a failure: the agent retries on its own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub will_retry: bool,
}

impl Compaction {
    /// A compaction with the given status and nothing else known yet.
    pub fn new(id: impl Into<CompactionId>, status: CompactionStatus) -> Self {
        Self {
            id: id.into(),
            status,
            reason: None,
            summary: None,
            tokens_before: None,
            error: None,
            will_retry: false,
        }
    }
}

/// One choice of a question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionOption {
    /// Value sent back when the user picks it.
    pub id: String,
    /// Label.
    pub name: String,
}

/// What kind of answer a question expects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum QuestionKind {
    /// Free text.
    Text,
    /// One choice, or several when `multi` is set.
    Choice {
        /// The choices.
        options: Vec<QuestionOption>,
        /// Several choices may be picked.
        #[serde(default)]
        multi: bool,
    },
}

/// How a question was answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum QuestionResolution {
    /// The user answered: the text of a text question, or the ids of the picked options.
    Answered {
        /// The answers.
        answers: Vec<String>,
    },
    /// The user declined to answer.
    Declined,
    /// The question was dismissed or the turn was cancelled.
    Cancelled,
}

/// A question from the agent that blocks its turn until the user answers (ACP elicitation, Hermes clarify).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionRequest {
    /// Identifier used to answer it.
    pub id: QuestionId,
    /// The question.
    pub message: String,
    /// The expected answer.
    pub kind: QuestionKind,
    /// The answer, once given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<QuestionResolution>,
}
