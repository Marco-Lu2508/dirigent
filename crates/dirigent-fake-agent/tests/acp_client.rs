//! T2b acceptance tests: the ACP client in `dirigent-acp`, run against the merged fake agent binary.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::Path;
use std::time::{Duration, Instant};

use dirigent_acp::{AcpError, AcpEvent, AcpSession};
use dirigent_types::{
    PermissionResolution, SessionEventKind, StopReason, ToolCallStatus, ToolContent, Transcript,
    TranscriptItem,
};
use serde_json::json;
use support::acp::{
    drain, fake_agent_config, message_text, permission_request_id, scenario, until, updates, within,
    write_scenario,
};
use tokio::sync::mpsc;

/// Starts a session on the fake agent in `cwd`.
async fn start(cwd: &Path, script: Option<&Path>) -> (AcpSession, mpsc::Receiver<AcpEvent>) {
    AcpSession::start(fake_agent_config(cwd, script)).await.expect("session starts")
}

/// Compile-time check that a type is `Clone + Send + Sync`.
fn assert_shareable<T: Clone + Send + Sync>(_: &T) {}

/// Test 1: an echo prompt streams the text back and ends the turn.
#[tokio::test]
async fn t1_echo_prompt_streams_text_and_ends_turn() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (session, mut rx) = start(dir.path(), None).await;
        // Compile-time check: the handle is cheap to clone and shareable between tasks.
        assert_shareable(&session);

        let stop = session.prompt("hello".to_owned()).await.unwrap();
        assert_eq!(stop, StopReason::EndTurn);
        let events = drain(&mut rx).await;
        assert_eq!(message_text(&events), "hello");
        session.shutdown().await;
    })
    .await;
}

/// Test 2: message, thought, message gives three distinct ids in order, and folds into three items.
#[tokio::test]
async fn t2_streaming_assigns_distinct_ids_per_run() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let script = write_scenario(
            dir.path(),
            "stream.json",
            &json!({"chunk_delay_ms": 1, "prompts": [{"steps": [
                {"message": "one two"},
                {"thought": "hmm"},
                {"message": "three"}
            ]}]}),
        );
        let (session, mut rx) = start(dir.path(), Some(&script)).await;
        assert_eq!(session.prompt("go".to_owned()).await.unwrap(), StopReason::EndTurn);
        let events = drain(&mut rx).await;

        // One id per run: consecutive chunks of the same kind share it, a kind change starts a new one.
        let mut runs: Vec<(&'static str, String)> = Vec::new();
        for kind in updates(&events) {
            let (label, id) = match kind {
                SessionEventKind::AgentMessageChunk { id, .. } => ("message", id),
                SessionEventKind::ThoughtChunk { id, .. } => ("thought", id),
                other => panic!("unexpected update {other:?}"),
            };
            if runs.last().map(|(_, last)| last) != Some(&id.0) {
                runs.push((label, id.0));
            }
        }
        let labels: Vec<&str> = runs.iter().map(|(label, _)| *label).collect();
        assert_eq!(labels, ["message", "thought", "message"]);
        assert_ne!(runs[0].1, runs[1].1);
        assert_ne!(runs[1].1, runs[2].1);

        let mut transcript = Transcript::new();
        for kind in updates(&events) {
            transcript.apply(&kind);
        }
        assert_eq!(transcript.items.len(), 3);
        session.shutdown().await;
    })
    .await;
}

/// Test 3: a tool call arrives pending, then its update completes it with content.
#[tokio::test]
async fn t3_tool_call_then_completed_update() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (session, mut rx) = start(dir.path(), Some(&scenario("streaming.json"))).await;
        assert_eq!(session.prompt("stream please".to_owned()).await.unwrap(), StopReason::EndTurn);
        let events = drain(&mut rx).await;
        let all = updates(&events);

        let added = all.iter().find_map(|kind| match kind {
            SessionEventKind::ItemAdded(TranscriptItem::ToolCall(call)) => Some(call.clone()),
            _ => None,
        });
        let added = added.expect("a tool call item was added");
        assert_eq!(added.status, ToolCallStatus::Pending);

        let update = all
            .iter()
            .find_map(|kind| match kind {
                SessionEventKind::ToolCallUpdated(update) => Some(update.clone()),
                _ => None,
            })
            .expect("a tool call update was emitted");
        assert_eq!(update.id, added.id);
        assert_eq!(update.status, Some(ToolCallStatus::Completed));
        let content = update.content.expect("the update carries content");
        assert!(matches!(content.as_slice(), [ToolContent::Text { text }] if text == "done"));
        session.shutdown().await;
    })
    .await;
}

/// Test 4: a permission request is announced, `allow` lets the turn continue, and the resolution is emitted.
#[tokio::test]
async fn t4_permission_allow_continues_turn() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (session, mut rx) = start(dir.path(), Some(&scenario("permission.json"))).await;
        let turn = tokio::spawn({
            let session = session.clone();
            async move { session.prompt("permit it".to_owned()).await }
        });

        let mut events = until(&mut rx, |event| permission_request_id(event).is_some()).await;
        let id = permission_request_id(events.last().unwrap()).expect("request id");
        session.answer_permission(&id, Some("allow".to_owned())).unwrap();

        assert_eq!(turn.await.unwrap().unwrap(), StopReason::EndTurn);
        events.extend(drain(&mut rx).await);
        assert!(updates(&events).iter().any(|kind| matches!(
            kind,
            SessionEventKind::PermissionResolved { resolution: PermissionResolution::Selected { option_id }, .. }
                if option_id == "allow"
        )));
        assert!(message_text(&events).contains("continued"));
        session.shutdown().await;
    })
    .await;
}

/// Test 5: `reject` with `on_reject: end_turn` ends the turn before the remaining steps.
#[tokio::test]
async fn t5_permission_reject_ends_turn() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (session, mut rx) = start(dir.path(), Some(&scenario("permission.json"))).await;
        let turn = tokio::spawn({
            let session = session.clone();
            async move { session.prompt("permit it".to_owned()).await }
        });

        let mut events = until(&mut rx, |event| permission_request_id(event).is_some()).await;
        let id = permission_request_id(events.last().unwrap()).expect("request id");
        session.answer_permission(&id, Some("reject".to_owned())).unwrap();

        assert_eq!(turn.await.unwrap().unwrap(), StopReason::EndTurn);
        events.extend(drain(&mut rx).await);
        assert!(!message_text(&events).contains("continued"));
        session.shutdown().await;
    })
    .await;
}

/// Test 6: cancel stops a sleeping turn within a second, and resolves a pending permission request as cancelled.
#[tokio::test]
async fn t6_cancel_stops_turn_and_resolves_permission() {
    within(async {
        let dir = tempfile::tempdir().unwrap();

        let (session, _rx) = start(dir.path(), Some(&scenario("cancel.json"))).await;
        let turn = tokio::spawn({
            let session = session.clone();
            async move { session.prompt("slow".to_owned()).await }
        });
        tokio::time::sleep(Duration::from_millis(300)).await;
        let started = Instant::now();
        session.cancel().await.unwrap();
        assert_eq!(turn.await.unwrap().unwrap(), StopReason::Cancelled);
        assert!(started.elapsed() < Duration::from_secs(1), "cancel took {:?}", started.elapsed());
        session.shutdown().await;

        let (session, mut rx) = start(dir.path(), Some(&scenario("permission.json"))).await;
        let turn = tokio::spawn({
            let session = session.clone();
            async move { session.prompt("permit it".to_owned()).await }
        });
        let mut events = until(&mut rx, |event| permission_request_id(event).is_some()).await;
        session.cancel().await.unwrap();
        events.extend(drain(&mut rx).await);
        assert!(updates(&events).iter().any(|kind| matches!(
            kind,
            SessionEventKind::PermissionResolved { resolution: PermissionResolution::Cancelled, .. }
        )));
        assert_eq!(turn.await.unwrap().unwrap(), StopReason::Cancelled);
        session.shutdown().await;
    })
    .await;
}

/// Test 7: a prompt sent while a turn runs is refused with `Busy` at once.
#[tokio::test]
async fn t7_second_prompt_while_running_is_busy() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (session, _rx) = start(dir.path(), Some(&scenario("cancel.json"))).await;
        let first = tokio::spawn({
            let session = session.clone();
            async move { session.prompt("slow".to_owned()).await }
        });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(matches!(session.prompt("again".to_owned()).await, Err(AcpError::Busy)));
        session.cancel().await.unwrap();
        first.await.unwrap().unwrap();
        session.shutdown().await;
    })
    .await;
}

/// Test 8: a crashing agent yields `Exited`, and later calls return `Closed`.
#[tokio::test]
async fn t8_crash_reports_exit_and_closes_session() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (session, mut rx) = start(dir.path(), Some(&scenario("crash.json"))).await;
        let turn = tokio::spawn({
            let session = session.clone();
            async move { session.prompt("before crash".to_owned()).await }
        });
        let events = until(&mut rx, |event| matches!(event, AcpEvent::Exited { .. })).await;
        let Some(AcpEvent::Exited { reason }) = events.last() else {
            panic!("the last event is not Exited: {events:?}");
        };
        assert!(reason.contains("exited with"), "no exit status in: {reason}");
        assert!(reason.contains("fake agent crashing with code 3"), "stderr line missing from: {reason}");
        // The in-flight prompt fails; its exact error depends on which side of the race reports first.
        assert!(turn.await.unwrap().is_err());
        assert!(matches!(session.prompt("again".to_owned()).await, Err(AcpError::Closed)));
        session.shutdown().await;
    })
    .await;
}

/// A command that is not an ACP agent fails the handshake; its stderr must appear in the error.
#[tokio::test]
async fn t11_handshake_failure_includes_stderr() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let config = dirigent_acp::AcpSessionConfig {
            command: dirigent_acp::AgentCommand {
                program: "sh".to_owned(),
                args: vec!["-c".to_owned(), "echo auth token missing >&2; exit 4".to_owned()],
                env: Vec::new(),
                env_remove_prefixes: Vec::new(),
            },
            cwd: dir.path().to_path_buf(),
        };
        let Err(error) = AcpSession::start(config).await else {
            panic!("a non-ACP command must not start a session");
        };
        let text = error.to_string();
        assert!(matches!(error, AcpError::Initialize(_)), "wrong error: {text}");
        assert!(text.contains("auth token missing"), "stderr missing from: {text}");
        assert!(text.contains("exit"), "exit status missing from: {text}");
    })
    .await;
}

/// Test 9: the agent reads inside the session directory; a plain path outside and a symlink pointing outside
/// are refused, so the outside secret never reaches the transcript.
#[tokio::test]
async fn t9_file_access_is_confined_to_cwd() {
    within(async {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().join("work");
        std::fs::create_dir(&cwd).unwrap();
        let inside = cwd.join("notes.txt");
        std::fs::write(&inside, "inside-ok\n").unwrap();
        let outside_dir = root.path().join("outside");
        std::fs::create_dir(&outside_dir).unwrap();
        let outside = outside_dir.join("secret.txt");
        std::fs::write(&outside, "outside-secret\n").unwrap();
        let link = cwd.join("link.txt");
        std::os::unix::fs::symlink(&outside, &link).unwrap();

        let script = write_scenario(
            root.path(),
            "files.json",
            &json!({"prompts": [
                {"match": "inside", "steps": [ { "read_file": inside.display().to_string() } ]},
                {"match": "outside", "steps": [ { "read_file": outside.display().to_string() } ]},
                {"match": "link", "steps": [ { "read_file": link.display().to_string() } ]}
            ]}),
        );
        let (session, mut rx) = start(&cwd, Some(&script)).await;

        session.prompt("read inside".to_owned()).await.unwrap();
        let inside_text = message_text(&drain(&mut rx).await);
        assert!(inside_text.contains("inside-ok"), "inside read failed: {inside_text}");

        session.prompt("read outside".to_owned()).await.unwrap();
        let outside_text = message_text(&drain(&mut rx).await);
        assert!(!outside_text.contains("outside-secret"), "outside read leaked: {outside_text}");

        session.prompt("read link".to_owned()).await.unwrap();
        let link_text = message_text(&drain(&mut rx).await);
        assert!(!link_text.contains("outside-secret"), "symlink read leaked: {link_text}");
        session.shutdown().await;
    })
    .await;
}

/// Test 10: shutdown kills the agent process; the pid is gone afterwards and a second shutdown is harmless.
#[tokio::test]
async fn t10_shutdown_kills_process() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (session, mut rx) = start(dir.path(), None).await;
        let pid = session.process_id().expect("the agent process has a pid");
        assert!(process_alive(pid), "agent should be running before shutdown");

        session.shutdown().await;
        assert!(!process_alive(pid), "agent {pid} still exists after shutdown");
        session.shutdown().await;

        let events = drain(&mut rx).await;
        assert!(events.iter().any(|event| matches!(event, AcpEvent::Exited { .. })));
    })
    .await;
}

/// Whether a process with this id exists (`kill -0`; a zombie still counts, so this checks reaping too).
fn process_alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .arg("-0")
        .arg(pid.to_string())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}
