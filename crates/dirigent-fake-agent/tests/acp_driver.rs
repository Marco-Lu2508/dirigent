//! Acceptance tests for the ACP driver in `dirigent-drivers`, run against the merged fake agent binary.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "acp_driver/lifecycle.rs"]
mod lifecycle;
mod support;

use std::path::Path;
use std::time::Duration;

use dirigent_acp::AgentCommand;
use dirigent_drivers::acp::{AcpAgentConfig, AcpDriver};
use dirigent_drivers::{AgentDriver, DriverError, SessionCommand, SessionHandle, StartSession};
use dirigent_types::transcript::TranscriptItem;
use dirigent_types::{
    AgentCapabilities, AgentId, AgentInfo, AgentProtocol, SessionEventKind, SessionState, StopReason,
    Transcript,
};
use support::acp::{scenario, within};
use tokio::sync::oneshot;
use tokio::time::timeout;

/// Longest wait for a single event.
const EVENT_WAIT: Duration = Duration::from_secs(5);

/// A driver that runs `program` with `args` for every session.
fn driver_for(program: &str, args: Vec<String>) -> AcpDriver {
    AcpDriver::new(AcpAgentConfig {
        info: AgentInfo {
            id: AgentId::new("fake"),
            name: "Fake agent".to_owned(),
            protocol: AgentProtocol::Acp,
            available: true,
            description: None,
            runtime: None,
        },
        command: AgentCommand {
            program: program.to_owned(),
            args,
            env: Vec::new(),
            env_remove_prefixes: Vec::new(),
        },
    })
}

/// A driver that runs the fake agent binary, with the scenario file when one is given.
fn fake_driver(script: Option<&Path>) -> AcpDriver {
    let mut args = Vec::new();
    if let Some(script) = script {
        args.push("--script".to_owned());
        args.push(script.display().to_string());
    }
    driver_for(env!("CARGO_BIN_EXE_dirigent-fake-agent"), args)
}

/// Starts a session in `cwd` with the given driver.
async fn start(driver: &AcpDriver, cwd: &Path) -> SessionHandle {
    driver.start_session(StartSession::new(cwd)).await.expect("session starts")
}

/// The next event of a session, failing the test if none arrives in time.
async fn next(handle: &mut SessionHandle) -> SessionEventKind {
    timeout(EVENT_WAIT, handle.events.recv())
        .await
        .expect("event arrives in time")
        .expect("event stream is open")
}

/// Receives events until one satisfies `done`. Returns everything received, the matching event last.
async fn until(
    handle: &mut SessionHandle,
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
async fn send_prompt(handle: &SessionHandle, text: &str) -> Result<(), DriverError> {
    let (accepted, answer) = oneshot::channel();
    let command = SessionCommand::Prompt { text: text.to_owned(), accepted };
    handle.commands.send(command).await.expect("session accepts commands");
    answer.await.expect("prompt is answered")
}

/// Sends a command that expects no answer.
async fn send(handle: &SessionHandle, command: SessionCommand) {
    handle.commands.send(command).await.expect("session accepts commands");
}

fn is_idle(kind: &SessionEventKind) -> bool {
    matches!(kind, SessionEventKind::StateChanged(SessionState::Idle))
}

/// Test 1: start emits `Starting` then `Idle`, and the capabilities match the fake agent's initialise response.
#[tokio::test]
async fn t1_start_emits_starting_then_idle_with_capabilities() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let mut handle = start(&fake_driver(None), dir.path()).await;
        assert_eq!(next(&mut handle).await, SessionEventKind::StateChanged(SessionState::Starting));
        assert_eq!(next(&mut handle).await, SessionEventKind::StateChanged(SessionState::Idle));
        // The fake agent advertises no optional capabilities; cancel and steer are part of the ACP baseline
        // (steer is a side prompt next to the running turn, wave 6).
        assert_eq!(
            handle.capabilities,
            AgentCapabilities { cancel: true, steer: true, ..AgentCapabilities::default() }
        );
    })
    .await;
}

/// Test 2: a prompt emits the events in order, and folding them gives the expected transcript.
#[tokio::test]
async fn t2_prompt_emits_ordered_events_and_folds_to_transcript() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let mut handle = start(&fake_driver(None), dir.path()).await;
        next(&mut handle).await;
        next(&mut handle).await;

        send_prompt(&handle, "hello").await.unwrap();
        let events = until(&mut handle, is_idle).await;

        assert!(matches!(&events[0], SessionEventKind::ItemAdded(TranscriptItem::UserMessage { .. })));
        assert_eq!(events[1], SessionEventKind::StateChanged(SessionState::Running));
        let end = events.len() - 2;
        assert!(events[2..end].iter().all(|e| matches!(e, SessionEventKind::AgentMessageChunk { .. })));
        assert_eq!(events[end], SessionEventKind::TurnEnded { stop_reason: StopReason::EndTurn });

        let mut transcript = Transcript::new();
        for event in &events {
            transcript.apply(event);
        }
        assert_eq!(transcript.items.len(), 3);
        assert!(matches!(&transcript.items[0], TranscriptItem::UserMessage { text, .. } if text == "hello"));
        assert!(matches!(&transcript.items[1], TranscriptItem::AgentMessage { text, .. } if text == "hello"));
        assert!(matches!(
            &transcript.items[2],
            TranscriptItem::TurnEnded { stop_reason: StopReason::EndTurn }
        ));
    })
    .await;
}

/// Test 3: a second prompt during a turn is answered `Busy`.
#[tokio::test]
async fn t3_second_prompt_during_turn_is_busy() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let mut handle = start(&fake_driver(Some(&scenario("cancel.json"))), dir.path()).await;
        next(&mut handle).await;
        next(&mut handle).await;

        send_prompt(&handle, "slow").await.unwrap();
        assert!(matches!(send_prompt(&handle, "again").await, Err(DriverError::Busy)));

        send(&handle, SessionCommand::Cancel { reply: tokio::sync::oneshot::channel().0 }).await;
        until(&mut handle, is_idle).await;
    })
    .await;
}
