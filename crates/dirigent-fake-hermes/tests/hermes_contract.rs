//! HM-H9 real Hermes contract suite. Every test is `#[ignore]`: it needs a pinned Hermes (v0.23.3) and a
//! `dirigent-fake-llm` server, which only the `hermes-contract` CI job provides (`scripts/hermes-contract/run.sh`).
//! Locally these tests only have to compile. The script sets the environment below and points the throwaway
//! `HERMES_HOME` at its own `config.yaml`, never at a caller's home.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use dirigent_drivers::hermes::{
    HermesDriver, HermesInstance, HermesInstanceConfig, ProfileFilter, Transport,
};
use dirigent_drivers::{
    AgentDriver, AgentRequest, AgentResponse, SessionCommand, SessionHandle, StartSession,
};
use dirigent_types::{
    AgentBinding, ControlValue, PermissionOptionKind, QuestionResolution, ScheduleAction, ScheduleDraft,
    SessionEventKind, SessionState, ToolCallStatus, ToolContent, TranscriptItem,
};
use tokio::time::timeout;

#[path = "hermes_fixture/capture.rs"]
#[allow(dead_code)]
mod capture;
#[path = "hermes_fixture/normalise.rs"]
#[allow(dead_code)]
mod normalise;
#[path = "hermes_fixture/record.rs"]
#[allow(dead_code)]
mod record;

use capture::Capture;

/// Environment set by `scripts/hermes-contract/run.sh`. Missing values fail the test instead of falling back to
/// the caller's own Hermes.
struct Contract {
    /// The pinned `hermes` executable inside the container.
    program: String,
    /// The throwaway `HERMES_HOME` whose `config.yaml` points at the fake LLM.
    home: PathBuf,
    /// The working directory of the sessions.
    cwd: PathBuf,
}

impl Contract {
    fn from_env() -> Self {
        let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} must be set by run.sh"));
        Self {
            program: var("DIRIGENT_HERMES_CONTRACT_BIN"),
            home: PathBuf::from(var("DIRIGENT_HERMES_CONTRACT_HOME")),
            cwd: PathBuf::from(var("DIRIGENT_HERMES_CONTRACT_CWD")),
        }
    }

    fn driver(&self) -> HermesDriver {
        let cfg = HermesInstanceConfig {
            id: "contract".to_owned(),
            program: self.program.clone(),
            home: Some(self.home.clone()),
            profiles: ProfileFilter::All,
            transport: Transport::Local,
            warm_spare: false,
        };
        HermesDriver::new(Arc::new(HermesInstance::new(cfg)), true)
    }

    async fn start(&self) -> SessionHandle {
        let params = StartSession::new(&self.cwd);
        self.driver().start_session(params).await.expect("start a session against the pinned Hermes")
    }
}

/// Receives events until `done` accepts one, with a generous bound for a real agent.
async fn until(
    handle: &mut SessionHandle,
    done: impl Fn(&SessionEventKind) -> bool,
) -> Vec<SessionEventKind> {
    let mut seen = Vec::new();
    loop {
        let event = timeout(Duration::from_secs(120), handle.events.recv())
            .await
            .expect("no event within 120 s")
            .unwrap_or_else(|| panic!("event channel closed early; saw {seen:?}"));
        let finished = done(&event);
        seen.push(event);
        if finished {
            return seen;
        }
    }
}

async fn prompt(handle: &SessionHandle, text: &str) {
    let (accepted, answer) = tokio::sync::oneshot::channel();
    handle
        .commands
        .send(SessionCommand::Prompt { text: text.to_owned(), accepted })
        .await
        .expect("send prompt");
    answer.await.expect("prompt answer").expect("prompt accepted");
}

fn is_turn_end(event: &SessionEventKind) -> bool {
    matches!(event, SessionEventKind::TurnEnded { .. })
}

/// Test 1: a text reply streams, the turn ends, and the title updates.
#[tokio::test]
#[ignore = "needs the pinned Hermes and fake LLM from the hermes-contract CI job"]
async fn contract_1_text_reply_streams_ends_turn_and_sets_title() {
    let contract = Contract::from_env();
    let capture = Capture::begin().await;
    let mut handle = contract.start().await;
    until(&mut handle, |e| matches!(e, SessionEventKind::StateChanged(SessionState::Idle))).await;
    prompt(&handle, "say hello").await;
    let events = until(&mut handle, is_turn_end).await;
    assert!(
        events.iter().any(|e| matches!(e, SessionEventKind::AgentMessageChunk { .. })),
        "a streamed message arrives before the turn ends"
    );
    assert!(events.iter().any(|e| matches!(e, SessionEventKind::TitleChanged(_))), "the title updates");
    record::record_or_compare("contract_1_text_reply", &capture.steps());
}

/// Test 2: a terminal tool call asks for approval; allowing it once completes the card.
#[tokio::test]
#[ignore = "needs the pinned Hermes and fake LLM from the hermes-contract CI job"]
async fn contract_2_terminal_approval_allow_once_completes_card() {
    let contract = Contract::from_env();
    let capture = Capture::begin().await;
    let mut handle = contract.start().await;
    until(&mut handle, |e| matches!(e, SessionEventKind::StateChanged(SessionState::Idle))).await;
    prompt(&handle, "run echo hi in the terminal").await;
    let events = until(&mut handle, |e| {
        matches!(e, SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(_)))
    })
    .await;
    let (request_id, option_id) = events
        .iter()
        .find_map(|e| match e {
            SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(r)) => {
                let allow = r.options.iter().find(|o| o.kind == PermissionOptionKind::AllowOnce)?;
                Some((r.id.clone(), allow.id.clone()))
            }
            _ => None,
        })
        .expect("a permission request offering allow_once");
    handle
        .commands
        .send(SessionCommand::AnswerPermission {
            request_id,
            option_id: Some(option_id),
            reply: tokio::sync::oneshot::channel().0,
        })
        .await
        .expect("answer permission");
    until(&mut handle, is_turn_end).await;
    record::record_or_compare("contract_2_terminal_approval", &capture.steps());
}

/// Test 3: an edit approval shows the diff; denying it fails the card.
#[tokio::test]
#[ignore = "needs the pinned Hermes and fake LLM from the hermes-contract CI job"]
async fn contract_3_edit_approval_shows_diff_and_deny_fails_card() {
    let contract = Contract::from_env();
    let capture = Capture::begin().await;
    let mut handle = contract.start().await;
    until(&mut handle, |e| matches!(e, SessionEventKind::StateChanged(SessionState::Idle))).await;
    prompt(&handle, "write the word hi into notes.txt").await;
    let events = until(&mut handle, |e| {
        matches!(e, SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(_)))
    })
    .await;
    // The approval card carries the diff of the edited file, as a Diff content block of its tool call.
    let shows_diff = events.iter().any(|e| match e {
        SessionEventKind::ItemAdded(TranscriptItem::ToolCall(call)) => call
            .content
            .iter()
            .any(|c| matches!(c, ToolContent::Diff { path, .. } if path.ends_with("notes.txt"))),
        _ => false,
    });
    assert!(shows_diff, "the edit approval shows the diff of notes.txt");
    // Deny through the offered `deny` option (`reject_once`). Answering with no option is a cancelled dialog, which
    // Hermes does not read as a denial: the owner keeps waiting for another viewer and the turn never ends.
    let (request_id, option_id) = events
        .iter()
        .find_map(|e| match e {
            SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(r)) => {
                let deny = r.options.iter().find(|o| o.kind == PermissionOptionKind::RejectOnce)?;
                Some((r.id.clone(), deny.id.clone()))
            }
            _ => None,
        })
        .expect("a permission request for the edit offering reject_once");
    handle
        .commands
        .send(SessionCommand::AnswerPermission {
            request_id,
            option_id: Some(option_id),
            reply: tokio::sync::oneshot::channel().0,
        })
        .await
        .expect("deny permission");
    let after = until(&mut handle, is_turn_end).await;
    assert!(
        after.iter().any(|e| matches!(
            e,
            SessionEventKind::ToolCallUpdated(u) if u.status == Some(ToolCallStatus::Failed)
        )),
        "a denied edit fails its card"
    );
    record::record_or_compare("contract_3_edit_approval", &capture.steps());
}

/// Test 4: a clarify question. The ACP client does not advertise `elicitation.form`, so Hermes 0.23.3 asks it as a
/// permission request (one `allow_once` option per choice plus `skip`, `acp_adapter/elicitation.py`
/// `build_clarify_permission`); the driver has no question dialog and refuses `AnswerQuestion` as `Unsupported`.
/// The answer is the pick of a choice option, and the model receives it (its next scripted reply follows the answer).
#[tokio::test]
#[ignore = "needs the pinned Hermes and fake LLM from the hermes-contract CI job"]
async fn contract_4_clarify_question_answered_through_permission_choices() {
    let contract = Contract::from_env();
    let capture = Capture::begin().await;
    let mut handle = contract.start().await;
    until(&mut handle, |e| matches!(e, SessionEventKind::StateChanged(SessionState::Idle))).await;
    prompt(&handle, "ask me which colour").await;
    let events = until(&mut handle, |e| {
        matches!(e, SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(_)))
    })
    .await;
    assert!(
        !events.iter().any(|e| matches!(e, SessionEventKind::ItemAdded(TranscriptItem::Question(_)))),
        "without elicitation Hermes sends no question item"
    );
    let (request_id, option_id) = events
        .iter()
        .find_map(|e| match e {
            SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(r)) => {
                let blue = r.options.iter().find(|o| o.name.starts_with("blue"))?;
                assert!(
                    r.options.iter().any(|o| o.kind == PermissionOptionKind::RejectOnce),
                    "the question offers a skip option"
                );
                Some((r.id.clone(), blue.id.clone()))
            }
            _ => None,
        })
        .expect("a clarify request offering the choice `blue`");
    // The question dialog is not offered: the driver says so instead of pretending.
    let (reply, refused) = tokio::sync::oneshot::channel();
    handle
        .commands
        .send(SessionCommand::AnswerQuestion {
            request_id: dirigent_types::QuestionId::new("none"),
            answer: QuestionResolution::Answered { answers: vec!["blue".to_owned()] },
            reply,
        })
        .await
        .expect("answer question");
    assert!(matches!(refused.await.expect("answer ack"), Err(dirigent_drivers::DriverError::Unsupported(_))));
    handle
        .commands
        .send(SessionCommand::AnswerPermission {
            request_id,
            option_id: Some(option_id),
            reply: tokio::sync::oneshot::channel().0,
        })
        .await
        .expect("answer the clarify choice");
    let after = until(&mut handle, is_turn_end).await;
    assert!(
        after.iter().any(|e| matches!(
            e,
            SessionEventKind::AgentMessageChunk { text, .. } if text.contains("Blue it is.")
        )),
        "the model got the answer and replied"
    );
    record::record_or_compare("contract_4_clarify_question", &capture.steps());
}

/// Test 5: switching between two fake models through the config option. The script serves `fake-a` and `fake-b`.
#[tokio::test]
#[ignore = "needs the pinned Hermes and fake LLM from the hermes-contract CI job"]
async fn contract_5_switch_between_two_fake_models() {
    let contract = Contract::from_env();
    let capture = Capture::begin().await;
    let mut handle = contract.start().await;
    let started =
        until(&mut handle, |e| matches!(e, SessionEventKind::StateChanged(SessionState::Idle))).await;
    // Hermes names the model choices `provider:model` (`custom:dirigent-fake:fake-b`); find them by label.
    let choices = started
        .iter()
        .find_map(|e| match e {
            SessionEventKind::ControlsChanged(controls) => controls.get("model").map(|o| o.choices.clone()),
            _ => None,
        })
        .expect("Hermes reports a model control before Idle");
    for model in ["fake-b", "fake-a"] {
        let wanted = choices.iter().find(|c| c.name == model).expect("a model choice").value.clone();
        let (reply, answered) = tokio::sync::oneshot::channel();
        handle
            .commands
            .send(SessionCommand::SetControl {
                control_id: "model".to_owned(),
                value: ControlValue::Select(wanted.clone()),
                reply,
            })
            .await
            .expect("set model");
        answered.await.expect("set model answer").expect("model accepted");
        // The new value arrives as `ControlsChanged`; the model option must report the value we set.
        let events = until(&mut handle, |e| matches!(e, SessionEventKind::ControlsChanged(_))).await;
        let reported = events.iter().rev().find_map(|e| match e {
            SessionEventKind::ControlsChanged(controls) => controls.get("model").map(|o| o.value.clone()),
            _ => None,
        });
        assert_eq!(reported, Some(ControlValue::Select(wanted)), "the model control reports {model}");
    }
    record::record_or_compare("contract_5_switch_model", &capture.steps());
}

/// Test 7: admin round trips on the real gateway. Skill toggle, cron create and delete, memory edit and delete on
/// synthetic entries, and the profile list, all through `agent_request` on the pinned Hermes.
#[tokio::test]
#[ignore = "needs the pinned Hermes and fake LLM from the hermes-contract CI job"]
async fn contract_7_admin_round_trips_on_real_gateway() {
    let contract = Contract::from_env();
    let capture = Capture::begin().await;
    let driver = contract.driver();

    let profiles = match driver.agent_request(None, AgentRequest::Profiles).await.expect("profile list") {
        AgentResponse::Profiles(list) => list,
        other => panic!("profile list answered with {other:?}"),
    };
    assert!(!profiles.is_empty(), "the throwaway home has at least one profile");

    // Skill toggle on a synthetic skill name; the write must be acknowledged with `Done`.
    let toggled = driver
        .agent_request(
            None,
            AgentRequest::ToggleSkill { skill_id: "contract-synthetic-skill".to_owned(), enabled: false },
        )
        .await
        .expect("toggle a skill");
    assert!(matches!(toggled, AgentResponse::Done), "the skill toggle is acknowledged");

    // Cron create and delete on a synthetic job.
    let draft = ScheduleDraft {
        id: None,
        name: Some("contract-synthetic-job".to_owned()),
        schedule: "0 0 1 1 *".to_owned(),
        prompt: "synthetic contract prompt".to_owned(),
        delivery: None,
    };
    driver.agent_request(None, AgentRequest::SaveSchedule(draft)).await.expect("create cron job");
    let jobs = match driver.agent_request(None, AgentRequest::Schedules).await.expect("list cron jobs") {
        AgentResponse::Schedules(jobs) => jobs,
        other => panic!("schedules answered with {other:?}"),
    };
    let job = jobs
        .iter()
        .find(|j| j.name.as_deref() == Some("contract-synthetic-job"))
        .expect("the created cron job is listed");
    driver
        .agent_request(
            None,
            AgentRequest::ScheduleAction {
                job_id: job.id.clone(),
                owner: None,
                action: ScheduleAction::Delete,
            },
        )
        .await
        .expect("delete cron job");

    // Memory edit and delete on the synthetic entry that `run.sh` seeds into the throwaway home. Hermes' learning API
    // edits and deletes existing entries (`PUT`/`DELETE /api/learning/node`, ids `memory:<source>:<index>:<fingerprint>`
    // that name the entry's text); no route creates one. The id changes with an edit, so it is listed again.
    let contract = &contract;
    let find_entry = |text: &'static str| async move {
        match contract.driver().agent_request(None, AgentRequest::Memory).await.expect("list memory") {
            AgentResponse::Memory(snapshot) => snapshot.entries.into_iter().find(|e| e.text.contains(text)),
            other => panic!("memory answered with {other:?}"),
        }
    };
    let seeded = find_entry("contract-synthetic-memory").await.expect("the seeded synthetic memory entry");
    driver
        .agent_request(
            None,
            AgentRequest::SaveMemory {
                entry_id: seeded.id,
                text: "contract-synthetic-memory edited".to_owned(),
            },
        )
        .await
        .expect("edit the memory entry");
    let edited = find_entry("contract-synthetic-memory edited").await.expect("the edit is listed");
    driver
        .agent_request(None, AgentRequest::DeleteMemory { entry_id: edited.id })
        .await
        .expect("delete the memory entry");
    assert!(find_entry("contract-synthetic-memory").await.is_none(), "the entry is gone");
    record::record_or_compare("contract_7_admin_round_trips", &capture.steps());
}

#[tokio::test]
#[ignore = "needs the pinned Hermes and fake LLM from the hermes-contract CI job"]
async fn contract_6_close_then_resume_replays_history() {
    let contract = Contract::from_env();
    let capture = Capture::begin().await;
    let mut handle = contract.start().await;
    until(&mut handle, |e| matches!(e, SessionEventKind::StateChanged(SessionState::Idle))).await;
    prompt(&handle, "remember the word banana").await;
    until(&mut handle, is_turn_end).await;
    let agent_session_id = handle.agent_session_id.clone().expect("Hermes reports its session id at start");
    handle.commands.send(SessionCommand::Close).await.expect("close");
    until(&mut handle, |e| matches!(e, SessionEventKind::Closed)).await;

    // The closed session is in the throwaway home's state.db, not only in memory.
    let db = contract.home.join("state.db");
    assert!(db.is_file(), "Hermes persisted the session to {}", db.display());
    let conn = rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("open state.db read-only");
    let found: i64 = conn
        .query_row("SELECT COUNT(*) FROM sessions WHERE id = ?1", [&agent_session_id], |row| row.get(0))
        .expect("count the closed session");
    assert_eq!(found, 1, "the closed session is in state.db");

    // Resume with full replay: the replayed history includes the earlier user message.
    let mut params = StartSession::new(&contract.cwd);
    params.resume = Some(AgentBinding::new(agent_session_id));
    let mut resumed = contract.driver().start_session(params).await.expect("resume the closed session");
    let replayed =
        until(&mut resumed, |e| matches!(e, SessionEventKind::StateChanged(SessionState::Idle))).await;
    assert!(
        replayed.iter().any(|e| matches!(e, SessionEventKind::ItemAdded(TranscriptItem::UserMessage { .. }))),
        "the resumed session replays the earlier user message"
    );
    record::record_or_compare("contract_6_close_and_resume", &capture.steps());
}

/// Test 8: `DIRIGENT_RECORD=1` re-records the ACP and gateway fixtures, normalised (tests 1 to 7 write them). Without
/// the variable, tests 1 to 7 compare their normalised output with the committed fixtures and fail with a diff; this
/// test checks that the committed set is complete and well formed. While recording it only reports, because tests 1
/// to 7 may still be writing; the `hermes-contract` workflow checks the recorded set afterwards.
#[tokio::test]
#[ignore = "needs the pinned Hermes and fake LLM from the hermes-contract CI job"]
async fn contract_8_fixture_set_is_complete() {
    if record::recording() {
        eprintln!("recording into {}", record::fixture_dir().display());
        return;
    }
    for name in record::FIXTURE_NAMES {
        let path = record::fixture_path(name);
        let text = std::fs::read_to_string(&path).unwrap_or_else(|_| {
            panic!("fixture {} is missing; run the contract job with DIRIGENT_RECORD=1", path.display())
        });
        let steps: serde_json::Value = serde_json::from_str(&text)
            .unwrap_or_else(|e| panic!("fixture {} is not JSON: {e}", path.display()));
        assert!(steps.as_array().is_some_and(|a| !a.is_empty()), "fixture {} holds no steps", path.display());
    }
}
