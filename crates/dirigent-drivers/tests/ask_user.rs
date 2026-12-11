//! Acceptance tests of the ask-user policy, the answer checks and the dialog limits (P3 CO2), plus one ACP session test
//! (it starts the fake agent). The logic tests use no
//! agent process, no clock and no sleep.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use dirigent_drivers::ask::policy::{AskDecision, decide};
use dirigent_drivers::ask::resolve::{
    DISMISSED_RESULT, ResolveError, agent_result, dismissed, escape_text, resolve_answer, timed_out,
    timeout_resolution,
};
use dirigent_drivers::ask::{AskError, MAX_OPTIONS, MAX_QUESTIONS, build_dialog};
use dirigent_types::{
    AskPolicy, QuestionId, QuestionKind, QuestionOption, QuestionRequest, QuestionResolution,
};

fn option(id: &str, name: &str) -> QuestionOption {
    QuestionOption { id: id.to_owned(), name: name.to_owned() }
}

fn choice(id: &str, options: Vec<QuestionOption>, multi: bool) -> QuestionRequest {
    QuestionRequest {
        id: QuestionId::new(id),
        message: "Which colour?".to_owned(),
        kind: QuestionKind::Choice { options, multi },
        resolution: None,
    }
}

fn two_options() -> QuestionRequest {
    choice("q1", vec![option("1", "red"), option("2", "blue")], false)
}

fn text_question() -> QuestionRequest {
    QuestionRequest {
        id: QuestionId::new("t1"),
        message: "Name?".to_owned(),
        kind: QuestionKind::Text,
        resolution: None,
    }
}

fn answered(answers: &[&str]) -> QuestionResolution {
    QuestionResolution::Answered { answers: answers.iter().map(|a| (*a).to_owned()).collect() }
}

// Test 1: a dialog carries the questions and their options.
#[test]
fn dialog_holds_one_question_with_two_options() {
    let dialog = build_dialog(QuestionId::new("req"), vec![two_options()]).expect("build");
    assert_eq!(dialog.questions.len(), 1);
    let QuestionKind::Choice { options, .. } = &dialog.questions[0].kind else { panic!("choice") };
    assert_eq!(options.len(), 2);
}

// Test 2: picking option 2 answers with its id.
#[test]
fn picking_option_two_is_answered() {
    let resolution = resolve_answer(&two_options(), &["2".to_owned()]).expect("answer");
    assert_eq!(resolution, answered(&["2"]));
}

// Test 3: a dismissal gives the literal no-answer result, never an empty string.
#[test]
fn dismissal_gives_the_literal_no_answer_result() {
    assert_eq!(agent_result(&dismissed()), DISMISSED_RESULT);
    assert_eq!(DISMISSED_RESULT, r#"{"status":"dismissed"}"#);
    assert_ne!(agent_result(&dismissed()), "");
}

// Test 4: FailClosed refuses without a dialog.
#[test]
fn fail_closed_refuses() {
    assert_eq!(decide(AskPolicy::FailClosed, &two_options(), None), AskDecision::Refuse);
    assert_eq!(decide(AskPolicy::FailClosed, &two_options(), Some("1")), AskDecision::Refuse);
}

// Test 5: AutoDefault without a default refuses.
#[test]
fn auto_default_without_a_default_refuses() {
    assert_eq!(decide(AskPolicy::AutoDefault, &two_options(), None), AskDecision::Refuse);
}

// Test 6: AutoDefault with default option 1 answers with it.
#[test]
fn auto_default_with_default_option_one_answers_with_it() {
    let decision = decide(AskPolicy::AutoDefault, &two_options(), Some("1"));
    assert_eq!(decision, AskDecision::Default(option("1", "red")));
}

// AutoDefault never answers with an option the question did not offer.
#[test]
fn auto_default_refuses_an_unoffered_default() {
    assert_eq!(decide(AskPolicy::AutoDefault, &two_options(), Some("9")), AskDecision::Refuse);
}

// AskUser shows the dialog.
#[test]
fn ask_user_shows_the_dialog() {
    assert_eq!(decide(AskPolicy::AskUser, &two_options(), None), AskDecision::Dialog);
}

// Test 8: seven options is refused with the limit named.
#[test]
fn seven_options_are_refused() {
    let options: Vec<QuestionOption> = (0..7).map(|i| option(&i.to_string(), "x")).collect();
    let err = build_dialog(QuestionId::new("req"), vec![choice("q", options, false)]).unwrap_err();
    assert_eq!(err, AskError::TooManyOptions { max: MAX_OPTIONS, got: 7 });
}

// Test 9: five requests is refused with the limit named.
#[test]
fn five_questions_are_refused() {
    let questions: Vec<QuestionRequest> =
        (0..5).map(|i| choice(&i.to_string(), vec![option("1", "a")], false)).collect();
    let err = build_dialog(QuestionId::new("req"), questions).unwrap_err();
    assert_eq!(err, AskError::TooManyQuestions { max: MAX_QUESTIONS, got: 5 });
}

// Empty dialogs are refused.
#[test]
fn empty_dialog_is_refused() {
    assert_eq!(build_dialog(QuestionId::new("req"), Vec::new()).unwrap_err(), AskError::NoQuestions);
}

// Six options is the limit, and is allowed.
#[test]
fn six_options_are_allowed() {
    let options: Vec<QuestionOption> = (0..6).map(|i| option(&i.to_string(), "x")).collect();
    assert!(build_dialog(QuestionId::new("req"), vec![choice("q", options, false)]).is_ok());
}

// A reply naming an option the question did not offer is refused.
#[test]
fn unoffered_option_is_refused() {
    let err = resolve_answer(&two_options(), &["9".to_owned()]).unwrap_err();
    assert_eq!(err, ResolveError::UnknownOption("9".to_owned()));
}

// A single-choice question takes one pick.
#[test]
fn two_picks_on_a_single_choice_are_refused() {
    let err = resolve_answer(&two_options(), &["1".to_owned(), "2".to_owned()]).unwrap_err();
    assert_eq!(err, ResolveError::TooManyPicks { got: 2 });
}

// A multi-choice question takes several distinct picks.
#[test]
fn multi_choice_takes_distinct_picks() {
    let question = choice("q", vec![option("1", "a"), option("2", "b")], true);
    let resolution = resolve_answer(&question, &["1".to_owned(), "2".to_owned()]).expect("answer");
    assert_eq!(resolution, answered(&["1", "2"]));
    assert_eq!(
        resolve_answer(&question, &["1".to_owned(), "1".to_owned()]).unwrap_err(),
        ResolveError::DuplicateOption("1".to_owned())
    );
}

// An empty reply and an empty text are both refused as no answer.
#[test]
fn empty_replies_are_refused() {
    assert_eq!(resolve_answer(&two_options(), &[]).unwrap_err(), ResolveError::NoAnswer);
    assert_eq!(resolve_answer(&text_question(), &["  ".to_owned()]).unwrap_err(), ResolveError::NoAnswer);
    assert_eq!(resolve_answer(&text_question(), &["Ada".to_owned()]).expect("text"), answered(&["Ada"]));
}

// A timeout resolves to the safe default: a denial, which the agent sees as no answer.
#[test]
fn timeout_is_a_denial() {
    assert_eq!(timeout_resolution(), QuestionResolution::Declined);
    assert_eq!(agent_result(&timeout_resolution()), DISMISSED_RESULT);
}

// Timeouts use the injected clock: no sleep, no wall clock.
#[test]
fn timeout_follows_the_injected_clock() {
    assert!(!timed_out(1_000, 1_999, 1_000));
    assert!(timed_out(1_000, 2_000, 1_000));
    assert!(timed_out(1_000, 9_000, 1_000));
}

// Agent-written text is escaped before display.
#[test]
fn agent_text_is_escaped() {
    assert_eq!(escape_text("<b>&\"'"), "&lt;b&gt;&amp;&quot;&#x27;");
}

/// Builds the fake agent once per test binary (the driver crate does not own its binary) and returns its path.
fn fake_agent() -> std::path::PathBuf {
    use std::path::Path;
    static BUILT: std::sync::Once = std::sync::Once::new();
    let exe = std::env::current_exe().expect("test exe");
    let target =
        exe.parent().and_then(Path::parent).and_then(Path::parent).expect("target dir").to_path_buf();
    let bin = target.join("debug").join("dirigent-fake-agent");
    BUILT.call_once(|| {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let status = std::process::Command::new(cargo)
            .args(["build", "--quiet", "-p", "dirigent-fake-agent"])
            .current_dir(root)
            .env("CARGO_TARGET_DIR", &target)
            .status()
            .expect("run cargo build for the fake agent");
        assert!(status.success(), "building the fake agent failed");
    });
    bin
}

// CO2c: an ACP session has no question dialog yet. `AskDialog` and `AnswerQuestion` are `Unsupported`, so an agent's
// clarify question (the fake agent's `clarify-1` fallback) stays a permission request that `AnswerPermission` answers.
// CO2c replaces this with the typed `elicitation/create` path and turns the test into a dialog test.
#[tokio::test]
async fn acp_session_keeps_the_permission_request_for_a_clarify_question() {
    use dirigent_acp::AgentCommand;
    use dirigent_drivers::acp::{AcpAgentConfig, AcpDriver};
    use dirigent_drivers::{AgentDriver, DriverError, SessionCommand, StartSession};
    use dirigent_types::{AgentId, AgentInfo, AgentProtocol, SessionEventKind, TranscriptItem};
    use std::time::Duration;

    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dirigent-fake-agent/scenarios/hermes-elicitation.json");
    let driver = AcpDriver::new(AcpAgentConfig {
        info: AgentInfo {
            id: AgentId::new("fake"),
            name: "Fake agent".to_owned(),
            protocol: AgentProtocol::Acp,
            available: true,
            description: None,
            runtime: None,
        },
        command: AgentCommand {
            program: fake_agent().display().to_string(),
            args: vec!["--script".to_owned(), script.display().to_string()],
            env: Vec::new(),
            env_remove_prefixes: Vec::new(),
        },
    });
    let cwd = tempfile::tempdir().expect("cwd");
    let mut handle = driver.start_session(StartSession::new(cwd.path())).await.expect("start");
    let (accepted, accept) = tokio::sync::oneshot::channel();
    handle.commands.send(SessionCommand::Prompt { text: "ask".to_owned(), accepted }).await.expect("prompt");
    accept.await.expect("accepted").expect("prompt accepted");
    let mut request = None;
    while request.is_none() {
        let event = tokio::time::timeout(Duration::from_secs(20), handle.events.recv())
            .await
            .expect("an event in time")
            .expect("event stream open");
        match event {
            SessionEventKind::ItemAdded(TranscriptItem::Question(_)) => panic!("no question item on ACP"),
            SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(found)) => request = Some(found),
            _ => {}
        }
    }
    let request = request.expect("permission request");
    assert_eq!(request.options.len(), 3);
    // The dialog commands are refused, not faked.
    let (reply, outcome) = tokio::sync::oneshot::channel();
    let answer = QuestionResolution::Cancelled;
    let command = SessionCommand::AnswerQuestion { request_id: QuestionId::new("q"), answer, reply };
    handle.commands.send(command).await.expect("send");
    assert!(matches!(outcome.await.expect("outcome"), Err(DriverError::Unsupported(_))));
    let (perm_reply, _perm_answer) = tokio::sync::oneshot::channel();
    handle
        .commands
        .send(SessionCommand::AnswerPermission {
            request_id: request.id,
            option_id: Some("dev".to_owned()),
            reply: perm_reply,
        })
        .await
        .expect("answer");
    loop {
        let event = tokio::time::timeout(Duration::from_secs(20), handle.events.recv())
            .await
            .expect("an event in time")
            .expect("event stream open");
        if matches!(event, SessionEventKind::TurnEnded { .. }) {
            break;
        }
    }
    handle.commands.send(SessionCommand::Close).await.expect("close");
}
