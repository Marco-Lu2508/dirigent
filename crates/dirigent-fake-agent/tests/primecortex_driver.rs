//! `PrimeCortex` driver tests: the [`PrimeCortexDriver`] runs the fake ACP agent
//! (scripted `initialize` / `session/new` / `session/prompt` / `session/cancel` /
//! `session/request_permission`) under `PrimeCortex` identity. No real `primecortex`
//! binary and no model call is involved.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::Path;
use std::time::{Duration, Instant};

use dirigent_acp::AgentCommand;
use dirigent_drivers::primecortex::{ARGS, DEFAULT_MODEL, DEFAULT_REASONING, PROGRAM, PrimeCortexDriver};
use dirigent_drivers::{AgentDriver, DriverError, SessionCommand, StartSession};
use dirigent_types::transcript::TranscriptItem;
use dirigent_types::{PermissionResolution, SessionEventKind, SessionState, StopReason};
use tokio::sync::oneshot;
use tokio::time::timeout;

/// Longest wait for a single event.
const EVENT_WAIT: Duration = Duration::from_secs(5);

/// A `PrimeCortex` driver whose command runs the fake agent with `scenario`.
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
async fn send_prompt(handle: &dirigent_drivers::SessionHandle, text: &str) -> Result<(), DriverError> {
    let (accepted, answer) = oneshot::channel();
    let command = SessionCommand::Prompt { text: text.to_owned(), accepted };
    handle.commands.send(command).await.expect("session accepts commands");
    answer.await.expect("prompt is answered")
}

/// Sends a command that expects no answer.
async fn send(handle: &dirigent_drivers::SessionHandle, command: SessionCommand) {
    handle.commands.send(command).await.expect("session accepts commands");
}

fn is_idle(kind: &SessionEventKind) -> bool {
    matches!(kind, SessionEventKind::StateChanged(SessionState::Idle))
}

/// PC-1: the catalog launch is `primecortex acp` with the model and reasoning
/// defaults, and the driver carries `PrimeCortex` identity.
#[test]
fn pc1_catalog_launch_and_identity() {
    let command = PrimeCortexDriver::command();
    assert_eq!(command.program, PROGRAM);
    assert_eq!(command.args, ARGS);
    assert!(command.env.contains(&("PRIMECORTEX_MODEL".to_owned(), DEFAULT_MODEL.to_owned())));
    assert!(command.env.contains(&("PRIMECORTEX_REASONING".to_owned(), DEFAULT_REASONING.to_owned())));

    let driver = PrimeCortexDriver::new();
    assert_eq!(driver.info().id.as_str(), "primecortex");
    assert_eq!(driver.info().name, "PrimeCortex");
    assert_eq!(driver.info().protocol, dirigent_types::AgentProtocol::Acp);
}

/// PC-2: a missing binary is reported honestly as `NotFound`, like every catalog agent.
#[tokio::test]
async fn pc2_missing_binary_reports_not_found() {
    let driver = PrimeCortexDriver::with_command(AgentCommand {
        program: "primecortex-definitely-not-installed".to_owned(),
        args: ARGS.iter().map(|arg| (*arg).to_owned()).collect(),
        env: Vec::new(),
        env_remove_prefixes: Vec::new(),
    });
    let dir = tempfile::tempdir().unwrap();
    let error = driver.start_session(StartSession::new(dir.path())).await.expect_err("start fails");
    assert!(
        matches!(error, DriverError::NotFound(ref program) if program == "primecortex-definitely-not-installed"),
        "expected NotFound, got {error:?}"
    );
}

/// PC-3: initialize + session/new reach `Idle`; a prompt streams thought, tool card,
/// agent text and `TurnEnded(EndTurn)`.
#[tokio::test]
async fn pc3_prompt_streams_events_to_idle() {
    let dir = tempfile::tempdir().unwrap();
    let mut handle = driver(&scenario("primecortex.json"))
        .start_session(StartSession::new(dir.path()))
        .await
        .expect("session starts");
    assert_eq!(next(&mut handle).await, SessionEventKind::StateChanged(SessionState::Starting));
    assert_eq!(next(&mut handle).await, SessionEventKind::StateChanged(SessionState::Idle));
    assert!(handle.agent_session_id.is_some(), "session/new id is bound");

    send_prompt(&handle, "stream please").await.unwrap();
    let events = until(&mut handle, is_idle).await;
    assert!(events.contains(&SessionEventKind::TurnEnded { stop_reason: StopReason::EndTurn }));
    let text = |needle: &str| {
        events.iter().any(|kind| match kind {
            SessionEventKind::AgentMessageChunk { text, .. } => text.contains(needle),
            _ => false,
        })
    };
    assert!(text("primecortex"), "agent text streamed: {events:?}");
    assert!(
        events.iter().any(|kind| matches!(
            kind,
            SessionEventKind::ItemAdded(TranscriptItem::ToolCall(call)) if call.title == "Read notes"
        )),
        "tool card streamed: {events:?}"
    );
}

/// PC-4: a permission request reaches the approval UI surface (`PermissionRequest` +
/// `AwaitingPermission`); answering resolves it and the turn completes.
#[tokio::test]
async fn pc4_permission_roundtrip_through_approval_surface() {
    let dir = tempfile::tempdir().unwrap();
    let mut handle = driver(&scenario("primecortex.json"))
        .start_session(StartSession::new(dir.path()))
        .await
        .expect("session starts");
    next(&mut handle).await;
    next(&mut handle).await;

    send_prompt(&handle, "permit please").await.unwrap();
    let before = until(&mut handle, |kind| {
        matches!(kind, SessionEventKind::StateChanged(SessionState::AwaitingPermission))
    })
    .await;
    let request_id = before
        .iter()
        .find_map(|kind| match kind {
            SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(request)) => {
                Some(request.id.clone())
            }
            _ => None,
        })
        .expect("permission request is announced");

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
        id: request_id.clone(),
        resolution: PermissionResolution::Selected { option_id: "allow".to_owned() },
    }));
    assert!(after.contains(&SessionEventKind::TurnEnded { stop_reason: StopReason::EndTurn }));
}

/// PC-5: `Cancel` during a slow turn ends it promptly as cancelled and returns to `Idle`.
#[tokio::test]
async fn pc5_cancel_ends_slow_turn_promptly() {
    let dir = tempfile::tempdir().unwrap();
    let mut handle = driver(&scenario("primecortex.json"))
        .start_session(StartSession::new(dir.path()))
        .await
        .expect("session starts");
    next(&mut handle).await;
    next(&mut handle).await;

    send_prompt(&handle, "slow please").await.unwrap();
    until(&mut handle, |kind| matches!(kind, SessionEventKind::StateChanged(SessionState::Running))).await;

    let started = Instant::now();
    send(&handle, SessionCommand::Cancel { reply: tokio::sync::oneshot::channel().0 }).await;
    let events = until(&mut handle, is_idle).await;
    assert!(started.elapsed() < Duration::from_secs(1), "cancel took {:?}", started.elapsed());
    assert!(events.contains(&SessionEventKind::TurnEnded { stop_reason: StopReason::Cancelled }));
}
