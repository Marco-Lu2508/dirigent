//! CAT-10b acceptance tests: the ACP client over an attached byte stream instead of a child process.
//!
//! The tests spawn the fake agent themselves and hand its stdio, directly or pumped through in-memory pipes, to
//! `AcpSession::start_stream`. The lifecycle they attach stands in for what the sandbox does with a container exec:
//! it describes the end of the agent in its own words, counts the kills it receives and can stay silent about exits.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use dirigent_acp::{AcpError, AcpEvent, AcpSession, AcpSessionConfig, AgentLifecycle, AttachedStream};
use dirigent_types::{SessionEventKind, StopReason, ToolCallStatus};
use futures::future::BoxFuture;
use serde_json::json;
use support::acp::{
    drain, fake_agent_config, message_text, permission_request_id, scenario, until, updates, within,
    write_scenario,
};
use tokio::io::{AsyncWriteExt, DuplexStream};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::mpsc;

/// Bytes each in-memory pipe buffers before a writer has to wait.
const PIPE_BYTES: usize = 64 * 1024;

/// How the fake agent's stdio reaches the session.
#[derive(Clone, Copy)]
enum Wire {
    /// The agent's own pipes are the stream.
    Stdio,
    /// In-memory pipes between the session and the agent. The agent's stdin stays open after the session closed
    /// its side, like an exec stream that cannot half-close: only the lifecycle can end the agent.
    InMemory,
    /// The agent's own pipes, but the lifecycle cannot observe the exit and never reports one.
    SilentExit,
}

/// The lifecycle of the fake agent process, as a sandbox exec would report it.
struct ExecLifecycle {
    child: Child,
    kills: Arc<AtomicUsize>,
    silent: bool,
}

impl AgentLifecycle for ExecLifecycle {
    fn exited(&mut self) -> BoxFuture<'_, String> {
        Box::pin(async move {
            if self.silent {
                std::future::pending::<()>().await;
            }
            match self.child.wait().await {
                Ok(status) => format!("exec ended with {status}"),
                Err(error) => format!("exec lost: {error}"),
            }
        })
    }

    fn kill(&mut self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.kills.fetch_add(1, Ordering::SeqCst);
            let _ = self.child.start_kill();
            let _ = self.child.wait().await;
        })
    }
}

/// What a test keeps of the far end after the stream went to the session.
struct Probe {
    kills: Arc<AtomicUsize>,
    pid: u32,
}

impl Probe {
    fn kills(&self) -> usize {
        self.kills.load(Ordering::SeqCst)
    }
}

/// Spawns the agent that `config.command` describes, all stdio piped, and attaches it as a stream.
fn attach(config: &AcpSessionConfig, wire: Wire) -> (AttachedStream, Probe) {
    let mut child = Command::new(&config.command.program)
        .args(&config.command.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("the agent process starts");
    let pid = child.id().expect("a running child has a pid");
    let (stdin, stdout, stderr) =
        (child.stdin.take().unwrap(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let kills = Arc::new(AtomicUsize::new(0));
    let lifecycle = ExecLifecycle { child, kills: kills.clone(), silent: matches!(wire, Wire::SilentExit) };
    let stream = match wire {
        Wire::InMemory => {
            let (reader, writer) = pump(stdout, stdin);
            AttachedStream::new(reader, writer, lifecycle)
        }
        Wire::Stdio | Wire::SilentExit => AttachedStream::new(stdout, stdin, lifecycle),
    };
    (stream.with_stderr(stderr), Probe { kills, pid })
}

/// Connects the agent's pipes to a pair of in-memory streams, the way an exec stream of a container engine sits
/// between the client and the agent.
fn pump(mut agent_out: ChildStdout, mut agent_in: ChildStdin) -> (DuplexStream, DuplexStream) {
    let (client_read, mut exec_out) = tokio::io::duplex(PIPE_BYTES);
    let (mut exec_in, client_write) = tokio::io::duplex(PIPE_BYTES);
    tokio::spawn(async move {
        let _ = tokio::io::copy(&mut agent_out, &mut exec_out).await;
        let _ = exec_out.shutdown().await;
    });
    tokio::spawn(async move {
        let _ = tokio::io::copy(&mut exec_in, &mut agent_in).await;
        // Keep the agent's stdin open: the stream does not forward the end of the client's writes.
        std::future::pending::<()>().await;
    });
    (client_read, client_write)
}

/// Starts a session over an attached fake agent.
async fn start(config: AcpSessionConfig, wire: Wire) -> (AcpSession, mpsc::Receiver<AcpEvent>, Probe) {
    let (stream, probe) = attach(&config, wire);
    let (session, events) =
        AcpSession::start_stream(config, stream).await.expect("the session starts over the stream");
    (session, events, probe)
}

/// The reason of the `Exited` event that ends every event stream.
async fn exit_reason(rx: &mut mpsc::Receiver<AcpEvent>) -> String {
    match until(rx, |event| matches!(event, AcpEvent::Exited { .. })).await.pop() {
        Some(AcpEvent::Exited { reason }) => reason,
        other => panic!("expected the Exited event, got {other:?}"),
    }
}

/// Whether a process with this id exists (`kill -0`; a zombie counts, so this checks reaping too).
fn process_alive(pid: u32) -> bool {
    signal(pid, "-0")
}

/// Sends a signal through `kill(1)`; `true` if the process exists.
fn signal(pid: u32, flag: &str) -> bool {
    std::process::Command::new("kill")
        .args([flag, &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Test 1: over the agent's own pipes an echo prompt streams the text back and ends the turn; stopping the session
/// then kills the far end through its lifecycle exactly once and waits until it is gone.
#[tokio::test]
async fn t1_echo_over_stdio_then_stop_kills_through_the_lifecycle_once() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (session, mut rx, probe) = start(fake_agent_config(dir.path(), None), Wire::Stdio).await;
        assert_eq!(session.process_id(), None, "the lifecycle reports no process id");

        assert_eq!(session.prompt("hello".to_owned()).await.unwrap(), StopReason::EndTurn);
        assert_eq!(message_text(&drain(&mut rx).await), "hello");
        assert!(process_alive(probe.pid), "the agent should be running before the stop");

        session.shutdown().await;
        assert_eq!(probe.kills(), 1);
        assert!(!process_alive(probe.pid), "agent {} still exists after the stop returned", probe.pid);
        session.shutdown().await;
        assert_eq!(probe.kills(), 1, "a second stop must not kill again");
        assert!(exit_reason(&mut rx).await.starts_with("shut down by the client"));
    })
    .await;
}

/// Test 2: over in-memory pipes the conversation carries tool calls, a permission round trip, a cancel and file
/// reads; the client still reads inside the session directory only.
#[tokio::test]
async fn t2_in_memory_pipes_carry_tools_permission_cancel_and_confined_files() {
    within(async {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().join("work");
        std::fs::create_dir(&cwd).unwrap();
        std::fs::write(cwd.join("notes.txt"), "inside-ok\n").unwrap();
        std::fs::write(root.path().join("secret.txt"), "outside-secret\n").unwrap();
        let read = |path: std::path::PathBuf| json!([{ "read_file": path.display().to_string() }]);
        let script = write_scenario(
            root.path(),
            "conversation.json",
            &json!({"chunk_delay_ms": 1, "prompts": [
                {"match": "stream", "steps": [
                    {"tool_call": {"id": "c1", "title": "Read file", "kind": "read", "status": "pending"}},
                    {"tool_update": {"id": "c1", "status": "completed", "text": "done"}},
                    {"message": "final answer"}]},
                {"match": "permit", "steps": [
                    {"tool_call": {"id": "c2", "title": "Run rm", "kind": "execute", "status": "pending"}},
                    {"permission": {"tool_call_id": "c2", "title": "Run rm?",
                        "options": [{"id": "allow", "name": "Allow", "kind": "allow_once"}]}},
                    {"message": "continued"}]},
                {"match": "slow", "steps": [{"sleep_ms": 5000}, {"message": "never"}]},
                {"match": "inside", "steps": read(cwd.join("notes.txt"))},
                {"match": "outside", "steps": read(root.path().join("secret.txt"))}
            ]}),
        );
        let (session, mut rx, probe) = start(fake_agent_config(&cwd, Some(&script)), Wire::InMemory).await;

        // A tool call is announced and completed with content, then the message follows.
        assert_eq!(session.prompt("stream it".to_owned()).await.unwrap(), StopReason::EndTurn);
        let events = drain(&mut rx).await;
        assert_eq!(message_text(&events), "final answer");
        assert!(updates(&events).iter().any(|kind| matches!(
            kind,
            SessionEventKind::ToolCallUpdated(update) if update.status == Some(ToolCallStatus::Completed)
        )));

        // The permission request crosses the stream and the answer comes back, so the turn continues.
        let turn = tokio::spawn({
            let session = session.clone();
            async move { session.prompt("permit it".to_owned()).await }
        });
        let mut events = until(&mut rx, |event| permission_request_id(event).is_some()).await;
        let id = permission_request_id(events.last().unwrap()).expect("request id");
        session.answer_permission(&id, Some("allow".to_owned())).unwrap();
        assert_eq!(turn.await.unwrap().unwrap(), StopReason::EndTurn);
        events.extend(drain(&mut rx).await);
        assert!(message_text(&events).contains("continued"));

        // A cancel ends a sleeping turn within a second.
        let turn = tokio::spawn({
            let session = session.clone();
            async move { session.prompt("slow".to_owned()).await }
        });
        tokio::time::sleep(Duration::from_millis(300)).await;
        let started = Instant::now();
        session.cancel().await.unwrap();
        assert_eq!(turn.await.unwrap().unwrap(), StopReason::Cancelled);
        assert!(started.elapsed() < Duration::from_secs(1), "cancel took {:?}", started.elapsed());
        drain(&mut rx).await;

        // The agent's file reads are answered by the client, confined to the session directory.
        session.prompt("read inside".to_owned()).await.unwrap();
        assert!(message_text(&drain(&mut rx).await).contains("inside-ok"));
        session.prompt("read outside".to_owned()).await.unwrap();
        assert!(!message_text(&drain(&mut rx).await).contains("outside-secret"));

        session.shutdown().await;
        assert_eq!(probe.kills(), 1);
    })
    .await;
}

/// Test 3: an agent that ends by itself is reported in the lifecycle's words plus its stderr stream, and is not
/// killed; later calls see a closed session.
#[tokio::test]
async fn t3_agent_exit_is_reported_with_the_lifecycle_description_and_stderr() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let config = fake_agent_config(dir.path(), Some(&scenario("crash.json")));
        let (session, mut rx, probe) = start(config, Wire::Stdio).await;
        let turn = tokio::spawn({
            let session = session.clone();
            async move { session.prompt("before crash".to_owned()).await }
        });

        let reason = exit_reason(&mut rx).await;
        assert!(reason.contains("exec ended with exit status: 3"), "lifecycle text missing from: {reason}");
        assert!(reason.contains("fake agent crashing with code 3"), "stderr stream missing from: {reason}");
        assert!(turn.await.unwrap().is_err());
        assert!(matches!(session.prompt("again".to_owned()).await, Err(AcpError::Closed)));
        session.shutdown().await;
        assert_eq!(probe.kills(), 0, "an agent that ended by itself must not be killed");
    })
    .await;
}

/// Test 4: dropping the last handle ends the agent through the lifecycle, even when the stream cannot tell the
/// agent that the client went away.
#[tokio::test]
async fn t4_dropping_the_last_handle_kills_the_agent() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (session, _rx, probe) = start(fake_agent_config(dir.path(), None), Wire::InMemory).await;
        let clone = session.clone();
        drop(session);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(probe.kills(), 0, "a handle is still alive");
        assert!(process_alive(probe.pid));

        drop(clone);
        while probe.kills() == 0 || process_alive(probe.pid) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(probe.kills(), 1);
    })
    .await;
}

/// Test 5: a failed handshake reports the lifecycle's exit description and the stderr stream, and the agent is gone.
#[tokio::test]
async fn t5_failed_handshake_reports_exit_and_stderr() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let mut config = fake_agent_config(dir.path(), None);
        config.command.program = "sh".to_owned();
        config.command.args = vec!["-c".to_owned(), "echo auth token missing >&2; exit 4".to_owned()];
        let (stream, probe) = attach(&config, Wire::Stdio);
        let Err(error) = AcpSession::start_stream(config, stream).await else {
            panic!("a non-ACP command must not start a session");
        };
        let text = error.to_string();
        assert!(matches!(error, AcpError::Initialize(_)), "wrong error: {text}");
        assert!(text.contains("exec ended with exit status: 4"), "lifecycle text missing from: {text}");
        assert!(text.contains("auth token missing"), "stderr stream missing from: {text}");
        assert!(!process_alive(probe.pid), "the failed agent is still around");
    })
    .await;
}

/// Test 6: a working directory that does not exist is refused, and the agent that was attached is killed.
#[tokio::test]
async fn t6_missing_working_directory_is_refused_and_kills_the_agent() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let mut config = fake_agent_config(dir.path(), None);
        config.cwd = dir.path().join("missing");
        let (stream, probe) = attach(&config, Wire::Stdio);
        let Err(error) = AcpSession::start_stream(config, stream).await else {
            panic!("a missing working directory must not start a session");
        };
        assert!(matches!(error, AcpError::Spawn(_)), "wrong error: {error}");
        assert_eq!(probe.kills(), 1);
        assert!(!process_alive(probe.pid), "the attached agent is still running");
    })
    .await;
}

/// Test 7: when the stream's output ends and the lifecycle reports no exit, the session closes after the grace
/// period and the far end is killed.
#[tokio::test]
async fn t7_stream_end_without_an_exit_report_closes_the_session_and_kills() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (session, mut rx, probe) = start(fake_agent_config(dir.path(), None), Wire::SilentExit).await;
        assert!(signal(probe.pid, "-9"), "the agent could not be killed from outside");

        let reason = exit_reason(&mut rx).await;
        assert!(reason.contains("agent output ended"), "unexpected reason: {reason}");
        assert_eq!(probe.kills(), 1);
        assert!(matches!(session.prompt("again".to_owned()).await, Err(AcpError::Closed)));
    })
    .await;
}
