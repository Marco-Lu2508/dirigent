//! The ask-user policy: whether a question from an agent is shown, refused, or answered by its explicit default.

use dirigent_types::{AskPolicy, QuestionKind, QuestionOption, QuestionRequest};

/// What the policy does with one question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskDecision {
    /// Show the question to the user and wait for the answer.
    Dialog,
    /// Answer the agent with an explicit "no answer"; no dialog is shown.
    Refuse,
    /// Answer with this option of the question, without asking the user. The caller records it in the audit trail.
    Default(QuestionOption),
}

/// Decides how a question is handled under `policy`.
///
/// `default_id` is the explicit default option of the question, if the agent named one. `AutoDefault` answers only
/// with an option the question offers, so an answer never falls outside the offered set; without a default, or with a
/// default that the question does not offer, the decision is [`AskDecision::Refuse`].
#[must_use]
pub fn decide(policy: AskPolicy, request: &QuestionRequest, default_id: Option<&str>) -> AskDecision {
    match policy {
        AskPolicy::AskUser => AskDecision::Dialog,
        AskPolicy::FailClosed => AskDecision::Refuse,
        AskPolicy::AutoDefault => match (default_id, &request.kind) {
            (Some(id), QuestionKind::Choice { options, .. }) => options
                .iter()
                .find(|option| option.id == id)
                .cloned()
                .map_or(AskDecision::Refuse, AskDecision::Default),
            _ => AskDecision::Refuse,
        },
    }
}
