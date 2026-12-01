//! Folds a recorded `hermes-*` event stream into a transcript and checks the question it contains.
//!
//! The fixture is synthetic: hand-written events in the shared `SessionEventKind` JSON shape, not captured from a
//! real Hermes session. `dirigent-ui` is a binary crate, so this test folds through `dirigent_types::Transcript`
//! rather than the UI view model; the view model itself is covered by the unit tests in `src/question.rs`.

use dirigent_types::{QuestionResolution, SessionEventKind, Transcript, TranscriptItem};

const FIXTURE: &str = include_str!("fixtures/hermes-question.json");

/// The fixture as decoded events.
fn events() -> Vec<SessionEventKind> {
    let Ok(events) = serde_json::from_str(FIXTURE) else {
        panic!("fixture parses as session events");
    };
    events
}

/// Folds the given events, in order, into a fresh transcript.
fn fold(events: &[SessionEventKind]) -> Transcript {
    let mut transcript = Transcript::new();
    for event in events {
        transcript.apply(event);
    }
    transcript
}

#[test]
fn full_stream_folds_to_an_answered_question_between_the_messages() {
    let transcript = fold(&events());
    assert_eq!(transcript.items.len(), 4, "user, agent, question, agent: {:?}", transcript.items);
    let TranscriptItem::Question(question) = &transcript.items[2] else {
        panic!("expected a question at index 2, got {:?}", transcript.items[2]);
    };
    assert_eq!(question.message, "Which file should I start with?");
    assert_eq!(
        question.resolution,
        Some(QuestionResolution::Answered { answers: vec!["parser".to_owned()] })
    );
}

#[test]
fn stream_cut_before_the_resolution_leaves_the_question_waiting() {
    let all = events();
    let transcript = fold(&all[..3]);
    let TranscriptItem::Question(question) = &transcript.items[2] else {
        panic!("expected a question at index 2, got {:?}", transcript.items[2]);
    };
    assert_eq!(question.resolution, None);
}

#[test]
fn the_agent_text_after_the_answer_follows_the_question() {
    let transcript = fold(&events());
    let TranscriptItem::AgentMessage { text, .. } = &transcript.items[3] else {
        panic!("expected an agent message last, got {:?}", transcript.items[3]);
    };
    assert_eq!(text, "Starting with parser.rs.");
}
