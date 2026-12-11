//! The H9 contract scenarios 1, 2, 6 and 7, run against the remote Hermes over SSH. They assert behaviour only and
//! record nothing: the wire recordings belong to the local suite (`hermes_contract.rs`), and a remote run differs from
//! them in its paths and ids, so comparing the two would test the container layout, not the SSH transport.

use std::time::Duration;

use dirigent_drivers::{
    AgentDriver, AgentRequest, AgentResponse, SessionCommand, SessionHandle, StartSession,
};
use dirigent_types::{
    AgentBinding, PermissionOptionKind, ScheduleAction, ScheduleDraft, SessionEventKind, SessionState,
    TranscriptItem,
};
use tokio::time::timeout;

use crate::Remote;

/// Receives events until `done` accepts one, with a generous bound for a real agent over SSH.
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

fn is_idle(event: &SessionEventKind) -> bool {
    matches!(event, SessionEventKind::StateChanged(SessionState::Idle))
}

/// Contract 1: a text reply streams, the turn ends, and the title updates.
pub async fn text_reply(remote: &Remote) {
    let mut handle = remote.start().await;
    until(&mut handle, is_idle).await;
    prompt(&handle, "say hello").await;
    let events = until(&mut handle, is_turn_end).await;
    assert!(events.iter().any(|e| matches!(e, SessionEventKind::AgentMessageChunk { .. })));
    assert!(events.iter().any(|e| matches!(e, SessionEventKind::TitleChanged(_))), "the title updates");
}

/// Contract 2: a terminal tool call asks for approval; allowing it once completes the card.
pub async fn terminal_approval(remote: &Remote) {
    let mut handle = remote.start().await;
    until(&mut handle, is_idle).await;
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
}

/// Contract 6: close then resume with full replay. The closed session is checked in the container's `state.db`
/// through `python3` over SSH, because the database lives on the remote host.
pub async fn close_then_resume(remote: &Remote) {
    let mut handle = remote.start().await;
    until(&mut handle, is_idle).await;
    prompt(&handle, "remember the word banana").await;
    until(&mut handle, is_turn_end).await;
    let agent_session_id = handle.agent_session_id.clone().expect("Hermes reports its session id at start");
    handle.commands.send(SessionCommand::Close).await.expect("close");
    until(&mut handle, |e| matches!(e, SessionEventKind::Closed)).await;

    let found = remote.count_sessions_in_state_db(&agent_session_id);
    assert_eq!(found, 1, "the closed session is in the remote state.db");

    let mut params = StartSession::new(&remote.cwd);
    params.resume = Some(AgentBinding::new(agent_session_id));
    let mut resumed = remote.driver().start_session(params).await.expect("resume the closed session");
    let replayed = until(&mut resumed, is_idle).await;
    assert!(
        replayed.iter().any(|e| matches!(e, SessionEventKind::ItemAdded(TranscriptItem::UserMessage { .. }))),
        "the resumed session replays the earlier user message"
    );
}

/// Contract 7: admin round trips on the real gateway, over SSH. Synthetic skill, cron job and memory entry only.
pub async fn admin_round_trips(remote: &Remote) {
    let driver = remote.driver();

    let profiles = match driver.agent_request(None, AgentRequest::Profiles).await.expect("profile list") {
        AgentResponse::Profiles(list) => list,
        other => panic!("profile list answered with {other:?}"),
    };
    assert!(!profiles.is_empty(), "the throwaway home has at least one profile");

    let toggled = driver
        .agent_request(
            None,
            AgentRequest::ToggleSkill { skill_id: "contract-synthetic-skill".to_owned(), enabled: false },
        )
        .await
        .expect("toggle a skill");
    assert!(matches!(toggled, AgentResponse::Done));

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

    // Memory edit and delete on the entry `setup.sh` seeds into the container's MEMORY.md (see the local suite).
    let find_entry = |text: &'static str| async move {
        match remote.driver().agent_request(None, AgentRequest::Memory).await.expect("list memory") {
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
}
