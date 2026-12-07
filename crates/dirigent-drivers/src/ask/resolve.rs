//! Turns the user's reply (or a dismissal, a timeout or a default) into a resolution and the text the agent receives.
//! Answers are checked against the options the question offered; an unknown id is refused, never passed on.

use dirigent_types::{QuestionKind, QuestionRequest, QuestionResolution};

/// The literal "no answer" result returned to the agent on a dismissal, a decline or a timeout.
pub const DISMISSED_RESULT: &str = r#"{"status":"dismissed"}"#;

/// The time a dialog waits for the user before it resolves to the safe default, in milliseconds.
pub const DIALOG_TIMEOUT_MS: i64 = 300_000;

/// Text of the notice a driver adds after a question that nobody answered in time (resolved `Declined`). The server
/// recognises the defaulted resolutions by these texts and audits them (CO2c/CS), because `QuestionResolution` has no
/// room for a marker without changing its wire form.
pub const TIMEOUT_NOTICE: &str = "The question timed out and was declined.";
/// Text of the notice after a question the ask policy answered with its explicit default.
pub const POLICY_DEFAULT_NOTICE: &str = "The question was answered with the policy default.";
/// Text of the notice after a question the ask policy refused without asking the user.
pub const POLICY_REFUSED_NOTICE: &str = "The question was declined by the ask policy.";

/// Why a reply cannot be an answer to a question.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ResolveError {
    /// The reply names an option the question did not offer.
    #[error("option `{0}` is not offered by the question")]
    UnknownOption(String),
    /// The same option was picked twice.
    #[error("option `{0}` was picked twice")]
    DuplicateOption(String),
    /// A single-choice question received more than one pick.
    #[error("a single-choice question takes one pick, got {got}")]
    TooManyPicks {
        /// The number received.
        got: usize,
    },
    /// The reply holds no answer, or an empty text.
    #[error("the reply holds no answer")]
    NoAnswer,
}

/// Checks a reply against the question and returns the answered resolution.
///
/// For a text question `picked` holds the one text; for a choice question it holds option ids, one per pick.
///
/// # Errors
///
/// [`ResolveError::NoAnswer`] for an empty reply or an empty text, [`ResolveError::UnknownOption`] for an id the
/// question did not offer, [`ResolveError::DuplicateOption`] for a repeated id, and
/// [`ResolveError::TooManyPicks`] when a single-choice question receives more than one pick.
pub fn resolve_answer(
    request: &QuestionRequest,
    picked: &[String],
) -> Result<QuestionResolution, ResolveError> {
    if picked.is_empty() {
        return Err(ResolveError::NoAnswer);
    }
    match &request.kind {
        QuestionKind::Text => {
            let text = picked.first().map_or("", String::as_str);
            if picked.len() != 1 || text.trim().is_empty() {
                return Err(ResolveError::NoAnswer);
            }
            Ok(QuestionResolution::Answered { answers: vec![text.to_owned()] })
        }
        QuestionKind::Choice { options, multi } => {
            if !multi && picked.len() > 1 {
                return Err(ResolveError::TooManyPicks { got: picked.len() });
            }
            for (index, id) in picked.iter().enumerate() {
                if !options.iter().any(|option| &option.id == id) {
                    return Err(ResolveError::UnknownOption(id.clone()));
                }
                if picked.iter().take(index).any(|earlier| earlier == id) {
                    return Err(ResolveError::DuplicateOption(id.clone()));
                }
            }
            Ok(QuestionResolution::Answered { answers: picked.to_vec() })
        }
    }
}

/// The resolution of a dismissal: the user closed the dialog or the turn was cancelled.
#[must_use]
pub fn dismissed() -> QuestionResolution {
    QuestionResolution::Cancelled
}

/// The resolution of a timeout: the safe default is a denial, so the agent gets "no answer".
#[must_use]
pub fn timeout_resolution() -> QuestionResolution {
    QuestionResolution::Declined
}

/// Whether a dialog opened at `started_ms` has waited `limit_ms` by `now_ms`. Time comes from the caller, so tests
/// inject it and never sleep.
#[must_use]
pub fn timed_out(started_ms: i64, now_ms: i64, limit_ms: i64) -> bool {
    now_ms.saturating_sub(started_ms) >= limit_ms
}

/// The text the agent receives for a resolution. Never empty: a resolution without an answer is
/// [`DISMISSED_RESULT`], an explicit "no answer".
#[must_use]
pub fn agent_result(resolution: &QuestionResolution) -> String {
    match resolution {
        QuestionResolution::Answered { answers } if !answers.is_empty() => answers.join(", "),
        QuestionResolution::Answered { .. }
        | QuestionResolution::Declined
        | QuestionResolution::Cancelled => DISMISSED_RESULT.to_owned(),
    }
}

/// Escapes agent-written text for display (question text and option labels are untrusted).
#[must_use]
pub fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            other => out.push(other),
        }
    }
    out
}
