//! Wave 6 host-feature tests against the fake ACP agent: host `fs/*` callbacks with
//! approval, steering a running turn, the `dirigent/ping` health probe and
//! visible sub-agent messages. No real agent binary, no model call.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::Path;
use std::time::Duration;

use dirigent_acp::AgentCommand;
use dirigent_drivers::primecortex::PrimeCortexDriver;
use dirigent_drivers::{AgentDriver, SessionCommand, StartSession};
use dirigent_types::transcript::TranscriptItem;
use dirigent_types::{
    PermissionResolution, PromptInput, SessionEventKind, SessionState, SteerMode, SubagentDirection,
    SubagentMessage,
};
use tokio::sync::oneshot;
use tokio::time::timeout;

/// Longest wait for a single event.
const EVENT_WAIT: Duration = Duration::from_secs(10);

/// A `PrimeCortex` driver (generic ACP) running the fake agent with `scenario`.
fn driver(script: &Path) -> PrimeCortexDriver {
    PrimeCortexDriver::with_command(AgentCommand {
        program: env!("CARGO_BIN_EXE_dirigent-fake-agent").to_owned(),
        args: vec!["--script".to_owned(), script.display().to_string()],
        env: Vec::new(),
        env_remove_prefixes: Vec::new(),
    })
}

/// The scenario file of this crate.
fn scenario(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("scenarios").join(name)
}

/// The next event of a session, failing the test if none arrives in time.
async fn next(handle: &mut dirigent_drivers::SessionHandle) -> SessionEventKind {
    timeout(EVENT_WAIT, handle.events.recv())
        .await
        .expect("event arrives in time")
        .expect("event stream is open")
}

/// Receives events until one satisfies `done`. Returns everything received, matching last.
async fn until(
    handle: &mut dirigent_drivers::SessionHandle,
    done: impl Fn(&SessionEventKind) -> bool,
) -> Vec<SessionEventKind> {
    let mut seen = Vec::new();
    loop {
        let event = next(handle).await;
        let finished = done(&event);
        seen.push(event);
        if finished {
            return seen;
        }
    }
}

/// Sends a prompt and returns the acceptance result.
async fn send_prompt(handle: &dirigent_drivers::SessionHandle, text: &str) {
    let (accepted, answer) = oneshot::channel();
    let command = SessionCommand::Prompt { text: text.to_owned(), accepted };
    handle.commands.send(command).await.expect("session accepts commands");
    answer.await.expect("prompt is answered").expect("prompt accepted");
}

/// Sends a command that expects no answer.
async fn send(handle: &dirigent_drivers::SessionHandle, command: SessionCommand) {
    handle.commands.send(command).await.expect("session accepts commands");
}

fn is_awaiting(kind: &SessionEventKind) -> bool {
    matches!(kind, SessionEventKind::StateChanged(SessionState::AwaitingPermission))
}

fn is_idle(kind: &SessionEventKind) -> bool {
    matches!(kind, SessionEventKind::StateChanged(SessionState::Idle))
}

/// Starts a session in `dir` and drains the startup events (`Starting`, `Idle`).
async fn start(dir: &tempfile::TempDir) -> dirigent_drivers::SessionHandle {
    let mut handle = driver(&scenario("pc6-host-fs.json"))
        .start_session(StartSession::new(dir.path()))
        .await
        .expect("session starts");
    next(&mut handle).await;
    next(&mut handle).await;
    handle
}

/// The pending permission request id of the host write approval, if seen.
fn permission_id(events: &[SessionEventKind]) -> Option<dirigent_types::PermissionRequestId> {
    events.iter().find_map(|kind| match kind {
        SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(request)) => Some(request.id.clone()),
        _ => None,
    })
}

/// Finds the agent text of a turn.
fn agent_text(events: &[SessionEventKind]) -> String {
    events
        .iter()
        .filter_map(|kind| match kind {
            SessionEventKind::AgentMessageChunk { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// W6-1: an approved host write lands in the workspace; the agent sees "written".
#[tokio::test]
async fn w6_write_allowed_lands_in_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let mut handle = start(&dir).await;
    send_prompt(&handle, "write-allow please").await;
    let before = until(&mut handle, is_awaiting).await;
    let request_id = permission_id(&before).expect("host write approval is announced");
    send(
        &handle,
        SessionCommand::AnswerPermission {
            request_id: request_id.clone(),
            option_id: Some("allow".to_owned()),
            reply: tokio::sync::oneshot::channel().0,
        },
    )
    .await;
    let after = until(&mut handle, is_idle).await;
    assert!(after.contains(&SessionEventKind::PermissionResolved {
        id: request_id,
        resolution: PermissionResolution::Selected { option_id: "allow".to_owned() },
    }));
    assert!(agent_text(&after).contains("written"), "agent saw the write outcome: {after:?}");
    assert_eq!(std::fs::read_to_string(dir.path().join("out.txt")).unwrap(), "hello from agent");
}

/// W6-2: a rejected host write never touches the file system.
#[tokio::test]
async fn w6_write_rejected_leaves_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut handle = start(&dir).await;
    send_prompt(&handle, "write-reject please").await;
    let before = until(&mut handle, is_awaiting).await;
    let request_id = permission_id(&before).expect("host write approval is announced");
    send(
        &handle,
        SessionCommand::AnswerPermission {
            request_id,
            option_id: Some("reject".to_owned()),
            reply: tokio::sync::oneshot::channel().0,
        },
    )
    .await;
    let after = until(&mut handle, is_idle).await;
    assert!(agent_text(&after).contains("write error"), "agent saw the rejection: {after:?}");
    assert!(!dir.path().join("out.txt").exists(), "rejected write must not create the file");
}

/// W6-3: `allow_always` is remembered for the session: the second write to the same
/// path runs without a new approval.
#[tokio::test]
async fn w6_write_allow_always_skips_second_approval() {
    let dir = tempfile::tempdir().unwrap();
    let mut handle = start(&dir).await;
    send_prompt(&handle, "write-twice please").await;
    let before = until(&mut handle, is_awaiting).await;
    let request_id = permission_id(&before).expect("first write approval is announced");
    send(
        &handle,
        SessionCommand::AnswerPermission {
            request_id,
            option_id: Some("allow_always".to_owned()),
            reply: tokio::sync::oneshot::channel().0,
        },
    )
    .await;
    // No second AwaitingPermission: the turn must reach Idle without another answer.
    let after = until(&mut handle, is_idle).await;
    let approvals = after
        .iter()
        .filter(|kind| matches!(kind, SessionEventKind::StateChanged(SessionState::AwaitingPermission)))
        .count();
    assert_eq!(approvals, 0, "second write must not ask again: {after:?}");
    assert_eq!(std::fs::read_to_string(dir.path().join("out.txt")).unwrap(), "second");
}

/// W6-4: a read outside the workspace is an error answer, never silently empty.
#[tokio::test]
async fn w6_read_escape_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let mut handle = start(&dir).await;
    send_prompt(&handle, "read-escape please").await;
    let events = until(&mut handle, is_idle).await;
    assert!(agent_text(&events).contains("read error"), "escape answered as error: {events:?}");
}

/// W6-5: a write outside the workspace is refused before any approval is asked.
#[tokio::test]
async fn w6_write_escape_needs_no_approval_and_fails() {
    let dir = tempfile::tempdir().unwrap();
    let mut handle = start(&dir).await;
    send_prompt(&handle, "write-escape please").await;
    let events = until(&mut handle, is_idle).await;
    assert!(!events.iter().any(is_awaiting), "escape must fail confinement before approval: {events:?}");
    assert!(agent_text(&events).contains("write error"), "escape answered as error: {events:?}");
}

/// W6-6: sub-agent messages arrive as their own transcript lines, both directions,
/// and never merge into the main agent's text.
#[tokio::test]
async fn w6_subagent_messages_are_own_lines() {
    let dir = tempfile::tempdir().unwrap();
    let mut handle = start(&dir).await;
    send_prompt(&handle, "submsg please").await;
    let events = until(&mut handle, is_idle).await;
    let messages: Vec<&SubagentMessage> = events
        .iter()
        .filter_map(|kind| match kind {
            SessionEventKind::SubagentMessage(message) => Some(message),
            _ => None,
        })
        .collect();
    assert_eq!(messages.len(), 2, "both sub-agent messages surface: {events:?}");
    assert_eq!(messages[0].subagent_id, "sub-1");
    assert_eq!(messages[0].direction, SubagentDirection::ToSubagent);
    assert_eq!(messages[0].text, "check the parser");
    assert_eq!(messages[1].direction, SubagentDirection::FromSubagent);
    assert_eq!(messages[1].text, "parser ok");
    let main = agent_text(&events);
    assert!(main.contains("done"), "main text still streams: {events:?}");
    assert!(!main.contains("check the parser"), "sub-agent text must not merge into main text");
}

/// W6-7: steering a running turn reaches the agent as a side prompt; steering an
/// idle session is `NoActiveTurn`.
#[tokio::test]
async fn w6_steer_running_turn_and_idle_rejection() {
    let dir = tempfile::tempdir().unwrap();
    let mut handle = start(&dir).await;

    // Idle: no active turn.
    let (reply, outcome) = oneshot::channel();
    send(&handle, SessionCommand::Steer { input: PromptInput::text("too early"), reply }).await;
    let idle_result = outcome.await.expect("steer answered");
    assert!(
        matches!(idle_result, Err(dirigent_drivers::DriverError::NoActiveTurn)),
        "idle steer: {idle_result:?}"
    );

    // Running turn: the side prompt is delivered.
    send_prompt(&handle, "slow please").await;
    until(&mut handle, |kind| matches!(kind, SessionEventKind::StateChanged(SessionState::Running))).await;
    let (reply, outcome) = oneshot::channel();
    send(&handle, SessionCommand::Steer { input: PromptInput::text("look left"), reply }).await;
    let mode = outcome.await.expect("steer answered").expect("steer accepted");
    assert_eq!(mode, SteerMode::Steered);
    send(&handle, SessionCommand::Cancel { reply: tokio::sync::oneshot::channel().0 }).await;
    until(&mut handle, is_idle).await;
}

/// W6-8: the health probe round-trips honestly. The fake agent has no
/// `dirigent/ping` method, so the answer is the documented `Unsupported`, and the
/// session stays alive and usable afterwards.
#[tokio::test]
async fn w6_healthcheck_honest_when_agent_has_no_ping() {
    let dir = tempfile::tempdir().unwrap();
    let mut handle = start(&dir).await;
    let (reply, outcome) = oneshot::channel();
    send(&handle, SessionCommand::Healthcheck { reply }).await;
    let result = outcome.await.expect("healthcheck answered");
    assert!(
        matches!(result, Err(dirigent_drivers::DriverError::Unsupported(_))),
        "agent without ping method must answer Unsupported: {result:?}"
    );
    // The session is unharmed: a normal prompt still runs.
    send_prompt(&handle, "echo hello").await;
    let events = until(&mut handle, is_idle).await;
    assert!(agent_text(&events).contains("echo hello"), "session usable after probe: {events:?}");
}
