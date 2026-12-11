//! P3 `CO2b`: the Hermes driver turns a clarify permission request into a question dialog when one is registered.
//! Runs against the fake Hermes and the fake agent's elicitation fallback (`clarify-1`, options `main`, `dev`,
//! `skip`); time comes from a manual clock, so no test waits for the 300 s timeout.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod driver_support;

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use dirigent_drivers::ask::resolve::{DIALOG_TIMEOUT_MS, POLICY_DEFAULT_NOTICE, TIMEOUT_NOTICE};
use dirigent_drivers::ask::{AskSettings, Clock};
use dirigent_drivers::{DriverError, SessionCommand, SessionHandle};
use dirigent_types::{
    AskPolicy, QuestionId, QuestionKind, QuestionOption, QuestionRequest, QuestionResolution,
    SessionEventKind, SessionState, TranscriptItem,
};
use driver_support::{Fixture, agent_text, is_state, notices, prompt, until, write_scenario};
use serde_json::json;
use tokio::sync::oneshot;

/// A clock the test moves by hand.
#[derive(Default)]
struct ManualClock(AtomicI64);

impl ManualClock {
    fn advance(&self, ms: i64) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// The fake agent's clarify question; a reject (`skip`) ends the turn, an answer lets it say "Continuing.".
fn scenario_file(dir: &std::path::Path) -> std::path::PathBuf {
    let option = |id: &str, kind: &str| json!({ "id": id, "name": id, "kind": kind });
    write_scenario(
        dir,
        "clarify.json",
        &json!({
            "chunk_delay_ms": 0,
            "prompts": [{ "steps": [
                { "elicitation": {
                    "message": "Which branch?",
                    "choices": ["main", "dev"],
                    "fallback": {
                        "tool_call_id": "clarify-1",
                        "title": "Which branch?",
                        "options": [option("main", "allow_once"), option("dev", "allow_once"), option("skip", "reject_once")],
                        "on_reject": "end_turn"
                    }
                } },
                { "message": "Continuing." },
                { "end": "end_turn" }
            ] }]
        }),
    )
}

fn question() -> QuestionRequest {
    QuestionRequest {
        id: QuestionId::new("q1"),
        message: "Which branch?".to_owned(),
        kind: QuestionKind::Choice {
            options: ["main", "dev"]
                .iter()
                .map(|id| QuestionOption { id: (*id).to_owned(), name: (*id).to_owned() })
                .collect(),
            multi: false,
        },
        resolution: None,
    }
}

/// A started session; `register` sends the dialog before the prompt, the way the server does.
async fn session(
    ask: impl FnOnce(Arc<ManualClock>) -> AskSettings,
    register: bool,
) -> (Fixture, SessionHandle, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::default());
    let Fixture { home, cwd, driver } = Fixture::new(&[], false);
    let fx = Fixture { home, cwd, driver: driver.with_ask(ask(clock.clone())) };
    let script = scenario_file(fx.cwd.path());
    let mut handle = fx.start(None, &script).await.expect("start");
    until(&mut handle, |e| is_state(e, &SessionState::Idle)).await;
    if register {
        let command =
            SessionCommand::AskDialog { request_id: QuestionId::new("req1"), questions: vec![question()] };
        handle.commands.send(command).await.expect("register the dialog");
    }
    prompt(&handle, "ask me").await.expect("prompt");
    (fx, handle, clock)
}

fn default_settings(clock: Arc<ManualClock>) -> AskSettings {
    let mut settings = AskSettings::with_clock(clock);
    settings.poll_ms = 10;
    settings
}

async fn answer(handle: &SessionHandle, picked: &str) -> Result<(), DriverError> {
    let (reply, outcome) = oneshot::channel();
    let answer = QuestionResolution::Answered { answers: vec![picked.to_owned()] };
    let command = SessionCommand::AnswerQuestion { request_id: QuestionId::new("req1"), answer, reply };
    handle.commands.send(command).await.expect("send answer");
    outcome.await.expect("answer outcome")
}

fn is_question(event: &SessionEventKind) -> bool {
    matches!(event, SessionEventKind::ItemAdded(TranscriptItem::Question(_)))
}

fn resolutions(events: &[SessionEventKind]) -> Vec<QuestionResolution> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEventKind::QuestionResolved { resolution, .. } => Some(resolution.clone()),
            _ => None,
        })
        .collect()
}

fn is_turn_end(event: &SessionEventKind) -> bool {
    matches!(event, SessionEventKind::TurnEnded { .. })
}

/// A registered dialog: the clarify request is emitted as a question, not as a permission request.
#[tokio::test]
async fn a_registered_dialog_emits_the_question() {
    let (_fx, mut handle, _clock) = session(default_settings, true).await;
    let events = until(&mut handle, |e| is_state(e, &SessionState::AwaitingInput)).await;
    let questions: Vec<_> = events.iter().filter(|e| is_question(e)).collect();
    assert_eq!(questions.len(), 1, "{events:?}");
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(_)))),
        "the permission request is not forwarded"
    );
    handle.commands.send(SessionCommand::Close).await.unwrap();
}

/// The user's answer resolves the question and Hermes goes on.
#[tokio::test]
async fn the_users_answer_resolves_the_question() {
    let (_fx, mut handle, _clock) = session(default_settings, true).await;
    until(&mut handle, |e| is_state(e, &SessionState::AwaitingInput)).await;
    answer(&handle, "dev").await.expect("valid answer");
    let events = until(&mut handle, is_turn_end).await;
    assert_eq!(resolutions(&events), vec![QuestionResolution::Answered { answers: vec!["dev".to_owned()] }]);
    assert!(agent_text(&events).contains("Continuing."), "an answer lets the turn go on");
    assert!(notices(&events).is_empty(), "a user answer is not a defaulted resolution");
    handle.commands.send(SessionCommand::Close).await.unwrap();
}

/// An answer outside the offered set is refused and changes nothing: the dialog is still open afterwards.
#[tokio::test]
async fn an_answer_outside_the_offered_set_is_refused_without_a_state_change() {
    let (_fx, mut handle, _clock) = session(default_settings, true).await;
    until(&mut handle, |e| is_state(e, &SessionState::AwaitingInput)).await;
    assert!(matches!(answer(&handle, "skip").await, Err(DriverError::Rejected(_))));
    assert!(matches!(answer(&handle, "no-such-branch").await, Err(DriverError::Rejected(_))));
    assert!(handle.events.try_recv().is_err(), "a refused answer emits no event");
    answer(&handle, "main").await.expect("the dialog is still open");
    let events = until(&mut handle, is_turn_end).await;
    assert_eq!(resolutions(&events).len(), 1, "{events:?}");
    handle.commands.send(SessionCommand::Close).await.unwrap();
}

/// A policy default inside the offered set answers at once, and the marker notice follows.
#[tokio::test]
async fn the_policy_default_answers_inside_the_set() {
    let ask = |clock| default_settings(clock).with_policy(AskPolicy::AutoDefault, Some("dev".to_owned()));
    let (_fx, mut handle, _clock) = session(ask, true).await;
    let events = until(&mut handle, is_turn_end).await;
    assert_eq!(resolutions(&events), vec![QuestionResolution::Answered { answers: vec!["dev".to_owned()] }]);
    assert_eq!(notices(&events).len(), 1);
    assert_eq!(notices(&events)[0].1, POLICY_DEFAULT_NOTICE);
    assert!(agent_text(&events).contains("Continuing."));
    assert!(!events.iter().any(|e| is_state(e, &SessionState::AwaitingInput)), "no dialog was shown");
    handle.commands.send(SessionCommand::Close).await.unwrap();
}

/// A default outside the offered set is never used: the question is declined.
#[tokio::test]
async fn a_default_outside_the_set_is_declined() {
    let ask =
        |clock| default_settings(clock).with_policy(AskPolicy::AutoDefault, Some("elsewhere".to_owned()));
    let (_fx, mut handle, _clock) = session(ask, true).await;
    let events = until(&mut handle, is_turn_end).await;
    assert_eq!(resolutions(&events), vec![QuestionResolution::Declined]);
    assert!(!agent_text(&events).contains("Continuing."), "a decline rejects the Hermes request");
    handle.commands.send(SessionCommand::Close).await.unwrap();
}

/// The timeout runs on the injected clock: before the limit nothing happens; past it the question is declined.
#[tokio::test]
async fn the_timeout_declines_with_the_manual_clock() {
    let (_fx, mut handle, clock) = session(default_settings, true).await;
    until(&mut handle, |e| is_state(e, &SessionState::AwaitingInput)).await;
    clock.advance(DIALOG_TIMEOUT_MS - 1);
    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
    assert!(handle.events.try_recv().is_err(), "nothing happens before the limit");
    clock.advance(1);
    let events = until(&mut handle, is_turn_end).await;
    assert_eq!(resolutions(&events), vec![QuestionResolution::Declined]);
    assert!(notices(&events).iter().any(|(_, text)| text == TIMEOUT_NOTICE), "the defaulted marker follows");
    assert!(!agent_text(&events).contains("Continuing."), "a timeout denies");
    handle.commands.send(SessionCommand::Close).await.unwrap();
}

/// Without a registered dialog the permission request is forwarded exactly as before.
#[tokio::test]
async fn without_a_dialog_the_permission_request_is_unchanged() {
    let (_fx, mut handle, _clock) = session(default_settings, false).await;
    let events = until(&mut handle, |e| {
        matches!(e, SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(_)))
    })
    .await;
    assert!(!events.iter().any(is_question), "no question item");
    let Some(SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(request))) = events.last() else {
        panic!("permission request expected");
    };
    assert_eq!(request.options.len(), 3);
    let awaiting = until(&mut handle, |e| is_state(e, &SessionState::AwaitingPermission)).await;
    assert!(!awaiting.iter().any(|e| is_state(e, &SessionState::AwaitingInput)));
    assert!(matches!(answer(&handle, "main").await, Err(DriverError::Unsupported(_))));
    let command = SessionCommand::AnswerPermission {
        request_id: request.id.clone(),
        option_id: Some("main".into()),
        reply: tokio::sync::oneshot::channel().0,
    };
    handle.commands.send(command).await.unwrap();
    let after = until(&mut handle, is_turn_end).await;
    assert!(after.iter().any(|e| matches!(e, SessionEventKind::PermissionResolved { .. })));
    handle.commands.send(SessionCommand::Close).await.unwrap();
}
