//! CO11 acceptance tests 1 to 3: the pure ask-user state. The module is included by path, as the other UI tests do.
#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/ask_state.rs"]
mod ask_state;

use ask_state::{AnswerRoute, AskState, answer_request, task_id_from_cwd};
use dirigent_types::{
    OrchEvent, QuestionId, QuestionKind, QuestionOption, QuestionRequest, QuestionResolution, SessionId,
    TaskId,
};

fn session() -> SessionId {
    SessionId::new("s1")
}

fn choice(id: &str, options: usize) -> QuestionRequest {
    let options =
        (0..options).map(|i| QuestionOption { id: format!("o{i}"), name: format!("Option {i}") }).collect();
    QuestionRequest {
        id: QuestionId::new(id),
        message: format!("Question {id}"),
        kind: QuestionKind::Choice { options, multi: false },
        resolution: None,
    }
}

fn asked(request: QuestionRequest) -> OrchEvent {
    OrchEvent::QuestionAsked { session: session(), request }
}

fn resolved(id: &str, resolution: QuestionResolution) -> OrchEvent {
    OrchEvent::QuestionResolved { session: session(), request: QuestionId::new(id), resolution }
}

fn two_requests() -> AskState {
    let mut state = AskState::default();
    state.apply(&asked(choice("q1", 3)));
    state.apply(&asked(choice("q2", 6)));
    state
}

#[test]
fn two_requests_make_one_dialog_with_their_options() {
    let state = two_requests();
    let dialog = state.dialog_for(&session()).expect("dialog");
    assert_eq!(dialog.requests.len(), 2);
    assert_eq!(dialog.requests[0].options.len(), 3);
    assert_eq!(dialog.requests[1].options.len(), 6);
    assert_eq!(dialog.requests[0].options[0], ("o0".to_owned(), "Option 0".to_owned()));
    assert!(dialog.requests.iter().all(|r| r.open));
}

#[test]
fn resolving_one_request_keeps_the_dialog_open_for_the_other() {
    let mut state = two_requests();
    state.apply(&resolved("q1", QuestionResolution::Answered { answers: vec!["o0".into()] }));
    let dialog = state.dialog_for(&session()).expect("dialog stays open");
    assert_eq!(dialog.requests.len(), 2);
    assert!(!dialog.requests[0].open);
    assert!(dialog.requests[0].outcome.is_some());
    assert!(dialog.requests[1].open);
}

#[test]
fn dismiss_sends_the_dismissal_but_closes_only_on_question_resolved() {
    let mut state = two_requests();
    let sent = state.dismiss(&session());
    assert_eq!(sent.len(), 2);
    assert!(sent.iter().all(|(_, resolution)| *resolution == QuestionResolution::Cancelled));
    let dialog = state.dialog_for(&session()).expect("no local close");
    assert!(dialog.requests.iter().all(|r| r.open && r.sending));
    // A second click does not send again.
    assert_eq!(state.dismiss(&session()).len(), 0);
    state.apply(&resolved("q1", QuestionResolution::Cancelled));
    assert!(state.dialog_for(&session()).is_some());
    state.apply(&resolved("q2", QuestionResolution::Cancelled));
    assert_eq!(state.dialog_for(&session()), None);
    assert_eq!(state.open_sessions().len(), 0);
}

#[test]
fn more_than_four_requests_open_a_second_dialog_and_options_stop_at_six() {
    let mut state = AskState::default();
    for i in 0..5 {
        state.apply(&asked(choice(&format!("q{i}"), 8)));
    }
    let dialog = state.dialog_for(&session()).expect("dialog");
    assert_eq!(dialog.requests.len(), 4);
    assert_eq!(dialog.requests[0].options.len(), 6);
    for i in 0..4 {
        state.apply(&resolved(&format!("q{i}"), QuestionResolution::Declined));
    }
    assert_eq!(state.dialog_for(&session()).expect("second dialog").requests.len(), 1);
}

#[test]
fn a_resolution_before_its_question_closes_it_and_repeats_are_ignored() {
    let mut state = AskState::default();
    state.apply(&resolved("q1", QuestionResolution::Declined));
    state.apply(&asked(choice("q1", 2)));
    assert_eq!(state.dialog_for(&session()), None);
    state.apply(&asked(choice("q1", 2)));
    assert_eq!(state.dialog_for(&session()), None);
}

#[test]
fn task_questions_go_to_the_task_route_and_sessions_to_the_session_route() {
    let mut state = AskState::default();
    let task = TaskId::new("t 1/x");
    state.link_task(session(), task);
    let answer = QuestionResolution::Cancelled;
    let (path, body) =
        answer_request(&state.route_for(&session()), &session(), &QuestionId::new("q1"), answer.clone());
    assert_eq!(path, "/api/v1/tasks/t%201%2Fx/answer");
    assert_eq!(body.answer, answer);
    let other = SessionId::new("s2");
    assert_eq!(state.route_for(&other), AnswerRoute::Session);
    let (path, _) = answer_request(&AnswerRoute::Session, &other, &QuestionId::new("q1"), answer);
    assert_eq!(path, "/api/v1/sessions/question");
}

#[test]
fn task_id_comes_from_the_run_directory_only() {
    assert_eq!(
        task_id_from_cwd("/home/x/.dirigent/tasks/t-1/run-9"),
        Some(TaskId::new("t-1")),
        "the server layout is <home>/tasks/<task>/<run>"
    );
    assert_eq!(task_id_from_cwd("/home/x/project"), None);
    assert_eq!(task_id_from_cwd("/home/x/tasks/only-task"), None, "the run segment is required");
    assert_eq!(task_id_from_cwd("/home/x/tasks/t 1/run-9"), None, "ids are plain components");
    assert_eq!(task_id_from_cwd("/home/x/tasks//run-9"), None);
    assert_eq!(task_id_from_cwd(""), None);
}

#[test]
fn link_from_cwd_links_only_known_tasks_and_unlink_forgets() {
    let mut state = AskState::default();
    let cwd = "/srv/tasks/t-1/run-9";
    assert!(state.link_from_cwd(session(), cwd, &[TaskId::new("t-1")]));
    assert_eq!(state.route_for(&session()), AnswerRoute::Task(TaskId::new("t-1")));
    // A task the board does not know is not linked by guessing.
    assert!(!state.link_from_cwd(SessionId::new("s2"), cwd, &[TaskId::new("other")]));
    assert_eq!(state.route_for(&SessionId::new("s2")), AnswerRoute::Session);
    // With no board loaded the cwd alone links (the answer path falls back on a 404).
    assert!(state.link_from_cwd(SessionId::new("s3"), cwd, &[]));
    state.unlink_task(&session());
    assert_eq!(state.route_for(&session()), AnswerRoute::Session);
}

#[test]
fn has_entry_covers_open_sending_and_resolved_requests() {
    let mut state = AskState::default();
    assert!(!state.has_entry(&QuestionId::new("q1")));
    state.apply(&asked(choice("q1", 2)));
    assert!(state.has_entry(&QuestionId::new("q1")));
    assert!(state.begin_send(&QuestionId::new("q1")));
    assert!(state.has_entry(&QuestionId::new("q1")), "still known while sending");
}
