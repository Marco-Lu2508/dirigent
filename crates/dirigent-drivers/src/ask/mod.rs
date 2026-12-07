//! Ask-user dialog for questions an agent asks on Hermes and ACP (P3 CO2).
//!
//! An agent question becomes an [`AskDialog`] of one to four [`QuestionRequest`]s, each with at most six options.
//! [`policy::decide`] says whether the dialog is shown, refused, or answered by an explicit default. Answers and
//! dismissals are checked and turned into the text the agent receives by [`resolve`].

pub mod policy;
pub mod resolve;

use dirigent_types::{AskPolicy, QuestionId, QuestionKind, QuestionRequest};

/// Source of the time the dialog timeout is measured with. Actors take it injected so tests never sleep.
pub trait Clock: Send + Sync + 'static {
    /// Milliseconds since an arbitrary fixed origin; only differences matter.
    fn now_ms(&self) -> i64;
}

/// The wall clock, for the production actors.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
    }
}

/// The policy of one session: holds the configured [`AskPolicy`] and decides each question with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AskPolicyEngine {
    policy: AskPolicy,
}

impl AskPolicyEngine {
    /// An engine applying `policy` to every question of the session.
    #[must_use]
    pub const fn new(policy: AskPolicy) -> Self {
        Self { policy }
    }

    /// The policy this engine applies.
    #[must_use]
    pub const fn policy(&self) -> AskPolicy {
        self.policy
    }

    /// Decides one question; see [`policy::decide`].
    #[must_use]
    pub fn decide(&self, request: &QuestionRequest, default_id: Option<&str>) -> policy::AskDecision {
        policy::decide(self.policy, request, default_id)
    }
}

/// Most questions one dialog may carry.
pub const MAX_QUESTIONS: usize = 4;
/// Most options one choice question may offer.
pub const MAX_OPTIONS: usize = 6;

/// Why an [`AskDialog`] cannot be built from the agent's questions.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AskError {
    /// The dialog carries no question at all.
    #[error("a dialog needs at least one question")]
    NoQuestions,
    /// The dialog carries more questions than [`MAX_QUESTIONS`].
    #[error("too many questions: at most {max}, got {got}")]
    TooManyQuestions {
        /// The limit.
        max: usize,
        /// The number received.
        got: usize,
    },
    /// A choice question offers more options than [`MAX_OPTIONS`].
    #[error("too many options: at most {max}, got {got}")]
    TooManyOptions {
        /// The limit.
        max: usize,
        /// The number received.
        got: usize,
    },
}

/// A dialog that asks the user one to [`MAX_QUESTIONS`] questions of one agent request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskDialog {
    /// The agent request the dialog answers.
    pub request_id: QuestionId,
    /// The questions, in the order the agent asked them.
    pub questions: Vec<QuestionRequest>,
}

/// Builds a dialog, enforcing the question and option limits.
///
/// # Errors
///
/// [`AskError::NoQuestions`] for an empty list, [`AskError::TooManyQuestions`] above [`MAX_QUESTIONS`], and
/// [`AskError::TooManyOptions`] when a choice question offers more than [`MAX_OPTIONS`] options.
pub fn build_dialog(request_id: QuestionId, questions: Vec<QuestionRequest>) -> Result<AskDialog, AskError> {
    if questions.is_empty() {
        return Err(AskError::NoQuestions);
    }
    if questions.len() > MAX_QUESTIONS {
        return Err(AskError::TooManyQuestions { max: MAX_QUESTIONS, got: questions.len() });
    }
    for question in &questions {
        if let QuestionKind::Choice { options, .. } = &question.kind
            && options.len() > MAX_OPTIONS
        {
            return Err(AskError::TooManyOptions { max: MAX_OPTIONS, got: options.len() });
        }
    }
    Ok(AskDialog { request_id, questions })
}
