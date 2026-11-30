//! Agent questions: a prompt that waits for the user's answer. The dialog controls (HM-H8b) build on this view model.

use dirigent_types::{QuestionKind, QuestionRequest, QuestionResolution};
use leptos::prelude::*;

/// What a question row shows, computed without the DOM so it can be tested natively.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionView {
    /// The question text.
    pub prompt: String,
    /// Choices as `(id, label)`. Empty for a free-text question.
    pub options: Vec<(String, String)>,
    /// Whether several choices may be picked.
    pub multi: bool,
    /// Status line once answered, declined or cancelled; `None` while waiting.
    pub outcome: Option<String>,
}

/// Builds the view model of a question from the transcript.
#[must_use]
pub fn question_view(request: &QuestionRequest) -> QuestionView {
    let (options, multi) = match &request.kind {
        QuestionKind::Text => (Vec::new(), false),
        QuestionKind::Choice { options, multi } => {
            (options.iter().map(|opt| (opt.id.clone(), opt.name.clone())).collect(), *multi)
        }
    };
    let outcome = request.resolution.as_ref().map(|resolution| match resolution {
        QuestionResolution::Answered { answers } => format!("Answered: {}", answers.join(", ")),
        QuestionResolution::Declined => "Declined".to_owned(),
        QuestionResolution::Cancelled => "Cancelled".to_owned(),
    });
    QuestionView { prompt: request.message.clone(), options, multi, outcome }
}

/// Renders a question. Choices are shown read-only here; answering is done by the dialog.
#[must_use]
pub fn question(request: &QuestionRequest) -> impl IntoView {
    let view_model = question_view(request);
    let choices =
        view_model.options.iter().map(|(_, label)| view! { <li>{label.clone()}</li> }).collect_view();
    let status = match view_model.outcome {
        Some(text) => view! { <p class="muted">{text}</p> }.into_any(),
        None => view! { <p class="muted">"Waiting for your answer."</p> }.into_any(),
    };
    view! {
        <section class="question" aria-label="Question from the agent">
            <p class="question-prompt">{view_model.prompt}</p>
            <ul class="question-options">{choices}</ul>
            {status}
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dirigent_types::{QuestionId, QuestionOption};

    fn request(kind: QuestionKind, resolution: Option<QuestionResolution>) -> QuestionRequest {
        QuestionRequest { id: QuestionId::new("q1"), message: "Which file?".into(), kind, resolution }
    }

    #[test]
    fn waiting_choice_question_lists_options() {
        let kind = QuestionKind::Choice {
            options: vec![QuestionOption { id: "a".into(), name: "a.rs".into() }],
            multi: true,
        };
        let view_model = question_view(&request(kind, None));
        assert_eq!(view_model.options, vec![("a".to_owned(), "a.rs".to_owned())]);
        assert!(view_model.multi);
        assert_eq!(view_model.outcome, None);
    }

    #[test]
    fn answered_question_shows_the_answers() {
        let resolution = QuestionResolution::Answered { answers: vec!["a".into(), "b".into()] };
        let view_model = question_view(&request(QuestionKind::Text, Some(resolution)));
        assert_eq!(view_model.options.len(), 0);
        assert_eq!(view_model.outcome.as_deref(), Some("Answered: a, b"));
    }

    #[test]
    fn declined_and_cancelled_are_labelled() {
        let declined = question_view(&request(QuestionKind::Text, Some(QuestionResolution::Declined)));
        let cancelled = question_view(&request(QuestionKind::Text, Some(QuestionResolution::Cancelled)));
        assert_eq!(declined.outcome.as_deref(), Some("Declined"));
        assert_eq!(cancelled.outcome.as_deref(), Some("Cancelled"));
    }
}
