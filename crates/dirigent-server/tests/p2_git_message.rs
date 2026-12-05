//! GIT24 acceptance tests: commit-message generation with a scripted agent. The agent runs in an empty scratch
//! directory, never in the repository; its answer is cleaned; permission requests are cancelled; a run can be
//! cancelled; a run lasts at most 90 seconds; two runs at once, one run per request id.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

#[allow(dead_code)]
mod git_support;
mod support;

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use dirigent_drivers::{AgentDriver, DriverError, SessionCommand, SessionHandle, StartSession};
use dirigent_git::message::clean_message;
use dirigent_git::testkit::FixtureRepo;
use dirigent_protocol::routes;
use dirigent_types::{
    AgentCapabilities, AgentId, AgentInfo, AgentProtocol, MessageId, PermissionRequest, PermissionRequestId,
    SessionEventKind, StopReason, TranscriptItem,
};
use futures::future::BoxFuture;
use git_support::GitTestServer;
use serde_json::{Value, json};
use support::TestOptions;
use tokio::sync::{Notify, mpsc};

type Log = Arc<StdMutex<Vec<String>>>;

/// What a scripted turn does.
#[derive(Clone)]
enum Mode {
    /// Answers with the script and ends the turn.
    Reply,
    /// Asks for a permission; the turn ends only after the gate is notified by an answer.
    Permission(Arc<Notify>),
    /// Never ends the turn.
    Silent,
}

/// A driver that follows the event contract and records what it was asked to do. Entries: `start:<cwd>`,
/// `prompt:<text>`, `answer:<option or none>`, `close`.
struct ScriptedDriver {
    info: AgentInfo,
    mode: Mode,
    answer: String,
    log: Log,
}

impl ScriptedDriver {
    fn new(mode: Mode, answer: &str) -> (Arc<Self>, Log) {
        let log: Log = Arc::default();
        let info = AgentInfo {
            id: AgentId::new("scripted"),
            name: "Scripted".to_owned(),
            protocol: AgentProtocol::Acp,
            available: true,
            description: None,
            runtime: None,
        };
        let driver = Self { info, mode, answer: answer.to_owned(), log: Arc::clone(&log) };
        (Arc::new(driver), log)
    }
}

fn note(log: &Log, entry: String) {
    log.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(entry);
}

impl AgentDriver for ScriptedDriver {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn start_session(&self, params: StartSession) -> BoxFuture<'_, Result<SessionHandle, DriverError>> {
        note(&self.log, format!("start:{}", params.cwd.display()));
        let (cmd_tx, cmd_rx) = mpsc::channel(16);
        let (ev_tx, ev_rx) = mpsc::channel(64);
        tokio::spawn(run_session(
            cmd_rx,
            ev_tx,
            self.mode.clone(),
            self.answer.clone(),
            Arc::clone(&self.log),
        ));
        Box::pin(async move {
            Ok(SessionHandle {
                capabilities: AgentCapabilities { cancel: true, ..AgentCapabilities::default() },
                agent_session_id: None,
                commands: cmd_tx,
                events: ev_rx,
            })
        })
    }
}

/// The command loop of one scripted session. Turns run in their own tasks so `Close` and answers are never blocked.
async fn run_session(
    mut commands: mpsc::Receiver<SessionCommand>,
    events: mpsc::Sender<SessionEventKind>,
    mode: Mode,
    answer: String,
    log: Log,
) {
    while let Some(command) = commands.recv().await {
        match command {
            SessionCommand::Prompt { text, accepted } => {
                note(&log, format!("prompt:{text}"));
                let _ = accepted.send(Ok(()));
                tokio::spawn(turn(events.clone(), mode.clone(), answer.clone()));
            }
            SessionCommand::AnswerPermission { option_id, .. } => {
                note(&log, format!("answer:{}", option_id.as_deref().unwrap_or("none")));
                if let Mode::Permission(gate) = &mode {
                    gate.notify_one();
                }
            }
            SessionCommand::Close => {
                note(&log, "close".to_owned());
                break;
            }
            _ => {}
        }
    }
}

/// One scripted turn: what the mode says, then the answer text and the end of the turn.
async fn turn(events: mpsc::Sender<SessionEventKind>, mode: Mode, answer: String) {
    match &mode {
        Mode::Reply => {}
        Mode::Permission(gate) => {
            let request = PermissionRequest {
                id: PermissionRequestId::new("perm-1"),
                tool_call_id: None,
                title: "Run a tool".to_owned(),
                options: Vec::new(),
                resolution: None,
            };
            let _ =
                events.send(SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(request))).await;
            gate.notified().await;
        }
        Mode::Silent => std::future::pending::<()>().await,
    }
    let _ = events
        .send(SessionEventKind::AgentMessageChunk { id: MessageId::new("scripted-msg"), text: answer })
        .await;
    let _ = events.send(SessionEventKind::TurnEnded { stop_reason: StopReason::EndTurn }).await;
}

/// Starts a server whose only agent is `driver`, with `fixture` registered as the project.
async fn start(driver: Arc<ScriptedDriver>, fixture: FixtureRepo) -> GitTestServer {
    let root = std::fs::canonicalize(fixture.root()).unwrap().display().to_string();
    let options = TestOptions {
        agents: Some(vec![driver as Arc<dyn AgentDriver>]),
        settings: Some(json!({ "general": { "project_roots": [root] } })),
        ..TestOptions::default()
    };
    GitTestServer::start_with_options(options, fixture).await
}

/// The request body of the generate route for the project of `server`.
fn req_body(server: &GitTestServer, request_id: &str, agent: Option<&str>, paths: &[&str]) -> Value {
    json!({
        "repo": { "type": "project", "project_id": server.project.as_str(), "worktree": null },
        "request_id": request_id,
        "agent_id": agent,
        "paths": paths,
    })
}

/// POSTs a generate request and returns its future; the body is owned by the future, so the future may be held.
async fn generate(
    server: &GitTestServer,
    request_id: &str,
    agent: Option<&str>,
    paths: &[&str],
) -> (u16, Value) {
    let body = req_body(server, request_id, agent, paths);
    server.post(GENERATE, &body).await
}

fn cancel_body(request_id: &str) -> Value {
    json!({ "request_id": request_id })
}

/// A repository with one commit `init` (a.txt = "a") and a staged change that appends "b" to a.txt.
fn staged_fixture() -> FixtureRepo {
    let fixture = FixtureRepo::new();
    fixture.write_bytes("a.txt", b"a\n");
    let _ = fixture.git(&["add", "a.txt"]);
    let _ = fixture.git(&["commit", "-q", "-m", "init"]);
    fixture.write_bytes("a.txt", b"a\nb\n");
    let _ = fixture.git(&["add", "a.txt"]);
    fixture
}

/// Waits (polling) until the log has an entry starting with `prefix`.
async fn wait_for(log: &Log, prefix: &str) {
    for _ in 0..1000 {
        if !entries(log, prefix).is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("no `{prefix}` entry in the agent log");
}

/// The log entries starting with `prefix`, without the prefix.
fn entries(log: &Log, prefix: &str) -> Vec<String> {
    log.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .filter_map(|entry| entry.strip_prefix(prefix).map(str::to_owned))
        .collect()
}

/// Waits until the log has `count` entries starting with `prefix`.
async fn wait_count(log: &Log, prefix: &str, count: usize) {
    for _ in 0..1000 {
        if entries(log, prefix).len() >= count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("fewer than {count} `{prefix}` entries");
}

const GENERATE: &str = routes::GIT_COMMIT_MESSAGE;
const CANCEL: &str = routes::GIT_COMMIT_MESSAGE_CANCEL;

/// Test 1: the agent gets the staged file and diff, the branch and the recent subjects; the answer is cleaned; no
/// session row exists; the scratch directory is gone; the agent's cwd is the empty scratch directory, not the repository.
#[tokio::test]
async fn staged_change_goes_to_a_scratch_agent_and_leaves_no_trace() {
    let (driver, log) = ScriptedDriver::new(Mode::Reply, "Add b to a.txt\n\nAppends a line.");
    let server = start(driver, staged_fixture()).await;
    let repo_root = std::fs::canonicalize(server.fixture.root()).unwrap();

    let (status, body) =
        server.post(GENERATE, &req_body(&server, "req-test-0001", Some("scripted"), &[])).await;
    assert_eq!(status, 200, "{body}");

    let prompts = entries(&log, "prompt:");
    assert_eq!(prompts.len(), 1);
    assert!(prompts[0].contains("a.txt"), "file name in prompt");
    assert!(prompts[0].contains("+b"), "diff text in prompt");
    assert!(prompts[0].contains("Branch: main"), "branch in prompt");
    assert!(prompts[0].contains("- init"), "recent subject in prompt");

    let starts = entries(&log, "start:");
    assert_eq!(starts.len(), 1);
    let cwd = PathBuf::from(&starts[0]);
    assert!(cwd.starts_with(server.server.data_dir.join("git-scratch")), "cwd is the scratch directory");
    assert!(!cwd.starts_with(&repo_root), "cwd is not the repository");

    let expected = clean_message("Add b to a.txt\n\nAppends a line.");
    assert_eq!(body["message"].as_str(), Some(expected.as_str()));
    assert!(!cwd.exists(), "scratch directory removed after success");

    let (status, list) = server.post(routes::LIST_SESSIONS, &json!({})).await;
    assert_eq!(status, 200, "{list}");
    assert_eq!(list["sessions"].as_array().map(Vec::len), Some(0), "no session row is created");
}

/// Test 2: a permission request from the agent is answered as cancelled, and the call still completes.
#[tokio::test]
async fn permission_request_is_cancelled_and_the_call_completes() {
    let gate = Arc::new(Notify::new());
    let (driver, log) = ScriptedDriver::new(Mode::Permission(Arc::clone(&gate)), "Add b\n");
    let server = start(driver, staged_fixture()).await;

    let call = generate(&server, "req-perm-0001", Some("scripted"), &[]);
    let (status, body) = tokio::time::timeout(Duration::from_secs(2), call)
        .await
        .expect("the call completes without waiting for the 90 s timeout");

    assert_eq!(status, 200, "{body}");
    assert_eq!(
        entries(&log, "answer:"),
        vec!["none".to_owned()],
        "the permission was answered with a cancel"
    );
}

/// Test 3: cancel ends the call with 409 and the agent sees Close; an unknown id is still acknowledged.
#[tokio::test]
async fn cancel_ends_the_call_and_closes_the_agent() {
    let (driver, log) = ScriptedDriver::new(Mode::Silent, "");
    let server = start(driver, staged_fixture()).await;

    let call = generate(&server, "req-cancel-0001", Some("scripted"), &[]);
    let cancel = async {
        wait_for(&log, "prompt:").await;
        let (status, _) = server.post(CANCEL, &cancel_body("req-cancel-0001")).await;
        assert_eq!(status, 200);
        let (status, _) = server.post(CANCEL, &cancel_body("req-unknown-0001")).await;
        assert_eq!(status, 200, "an unknown id is still acknowledged");
    };
    let ((status, body), ()) = tokio::join!(call, cancel);

    assert_eq!(status, 409, "{body}");
    assert!(body.to_string().contains("cancelled"), "{body}");
    wait_for(&log, "close").await;
    let scratch = server.server.data_dir.join("git-scratch").join("req-cancel-0001");
    assert!(!scratch.exists(), "scratch directory removed after cancel");
}

/// Test 4: no staged change gives 400 and the agent is never started; no agent at all gives 400.
#[tokio::test]
async fn nothing_to_commit_and_no_agent_are_400_without_starting_an_agent() {
    let (driver, log) = ScriptedDriver::new(Mode::Reply, "unused");
    let fixture = FixtureRepo::new();
    fixture.write_bytes("a.txt", b"a\n");
    let _ = fixture.git(&["add", "a.txt"]);
    let _ = fixture.git(&["commit", "-q", "-m", "init"]);
    let server = start(driver, fixture).await;

    let (status, body) =
        server.post(GENERATE, &req_body(&server, "req-empty-0001", Some("scripted"), &[])).await;
    assert_eq!(status, 400, "{body}");
    assert!(body.to_string().contains("nothing to commit"), "{body}");
    assert!(entries(&log, "start:").is_empty(), "the agent is never started");

    let (status, body) = server.post(GENERATE, &req_body(&server, "req-noagent-0001", None, &[])).await;
    assert_eq!(status, 400, "{body}");
    assert!(body.to_string().contains("no agent configured"), "{body}");
    assert!(entries(&log, "start:").is_empty(), "the agent is never started");

    for bad in ["short", "../../etc/passwd", "has space 12345", &"x".repeat(65)] {
        let (status, body) = server.post(GENERATE, &req_body(&server, bad, Some("scripted"), &[])).await;
        assert_eq!(status, 400, "request_id {bad:?} is refused: {body}");
    }
    assert!(entries(&log, "start:").is_empty(), "a refused request_id never starts an agent");
}

/// Test 5: a lock file and a 5,000-line change: the prompt stays within the patch budget plus the fixed header.
#[tokio::test]
async fn prompt_stays_within_the_budget_for_lockfiles_and_large_changes() {
    let fixture = FixtureRepo::new();
    fixture.write_bytes("seed.txt", b"seed\n");
    let _ = fixture.git(&["add", "seed.txt"]);
    let _ = fixture.git(&["commit", "-q", "-m", "init"]);
    let mut lock = String::new();
    for i in 0..5000 {
        let _ = writeln!(lock, "[[package]] name = \"pkg{i}\" version = \"1.0.{i}\"");
    }
    fixture.write_bytes("Cargo.lock", lock.as_bytes());
    let mut big = String::new();
    for i in 0..5000 {
        let _ = writeln!(big, "line {i} of a synthetic change");
    }
    fixture.write_bytes("big.txt", big.as_bytes());
    let _ = fixture.git(&["add", "Cargo.lock", "big.txt"]);

    let (driver, log) = ScriptedDriver::new(Mode::Reply, "Update lock and add big file");
    let server = start(driver, fixture).await;
    let (status, body) =
        server.post(GENERATE, &req_body(&server, "req-budget-0001", Some("scripted"), &[])).await;
    assert_eq!(status, 200, "{body}");

    let prompts = entries(&log, "prompt:");
    assert_eq!(prompts.len(), 1);
    assert!(prompts[0].len() <= 48_000 + 4_000, "prompt is {} bytes", prompts[0].len());
    assert!(!prompts[0].contains("pkg4999"), "the lock file's patch is never quoted");
}

/// Test 6: a third run at once gets 429; the same request id again gets 409 while its run is in flight.
#[tokio::test]
async fn third_parallel_run_is_rate_limited_and_a_repeated_id_conflicts() {
    let (driver, log) = ScriptedDriver::new(Mode::Silent, "");
    let server = start(driver, staged_fixture()).await;

    let first = generate(&server, "req-par-0001", Some("scripted"), &[]);
    let second = generate(&server, "req-par-0002", Some("scripted"), &[]);
    let check = async {
        wait_count(&log, "prompt:", 2).await;
        let (status, body) =
            server.post(GENERATE, &req_body(&server, "req-par-0001", Some("scripted"), &[])).await;
        assert_eq!(status, 409, "same request id while in flight: {body}");
        let (status, body) =
            server.post(GENERATE, &req_body(&server, "req-par-0003", Some("scripted"), &[])).await;
        assert_eq!(status, 429, "third parallel run: {body}");
        for id in ["req-par-0001", "req-par-0002"] {
            let (status, _) = server.post(CANCEL, &cancel_body(id)).await;
            assert_eq!(status, 200);
        }
    };
    let ((first_status, _), (second_status, _), ()) = tokio::join!(first, second, check);
    assert_eq!(first_status, 409, "cancelled run answers 409");
    assert_eq!(second_status, 409, "cancelled run answers 409");
}

/// Test 7: with paths given, the real index is untouched: its bytes are equal before and after.
#[tokio::test]
async fn explicit_paths_never_touch_the_real_index() {
    let fixture = FixtureRepo::new();
    fixture.write_bytes("a.txt", b"a\n");
    let _ = fixture.git(&["add", "a.txt"]);
    let _ = fixture.git(&["commit", "-q", "-m", "init"]);
    fixture.write_bytes("a.txt", b"a\nunstaged\n");
    let index_path = fixture.root().join(".git").join("index");
    let before = std::fs::read(&index_path).unwrap();

    let (driver, log) = ScriptedDriver::new(Mode::Reply, "Change a");
    let server = start(driver, fixture).await;
    let (status, body) =
        server.post(GENERATE, &req_body(&server, "req-index-0001", Some("scripted"), &["a.txt"])).await;
    assert_eq!(status, 200, "{body}");

    assert!(entries(&log, "prompt:")[0].contains("unstaged"), "the chosen path's change is quoted");
    assert_eq!(std::fs::read(&index_path).unwrap(), before, "the real index bytes are unchanged");
}

/// Test 3 (timeout part): a run that never ends its turn is answered 502 after 90 s. The clock is paused only once
/// the prompt is sent: git subprocesses need real I/O, and a paused clock would fire their own timeouts early.
#[tokio::test]
async fn silent_agent_times_out_after_ninety_seconds() {
    let (driver, log) = ScriptedDriver::new(Mode::Silent, "");
    let server = start(driver, staged_fixture()).await;

    let call = generate(&server, "req-timeout-0001", Some("scripted"), &[]);
    let pause = async {
        wait_for(&log, "prompt:").await;
        tokio::time::pause();
    };
    let ((status, body), ()) = tokio::join!(call, pause);
    assert_eq!(status, 502, "{body}");
    assert!(body.to_string().contains("did not answer in time"), "{body}");
    wait_for(&log, "close").await;
    let scratch = server.server.data_dir.join("git-scratch").join("req-timeout-0001");
    assert!(!scratch.exists(), "scratch directory removed after timeout");
}

/// Test 4b: a bad `request_id` is refused by validation before any agent or scratch directory exists. The repository
/// has a staged change, so only the validation can refuse these calls.
#[tokio::test]
async fn bad_request_ids_are_refused_before_any_run_starts() {
    let (driver, log) = ScriptedDriver::new(Mode::Reply, "unused");
    let server = start(driver, staged_fixture()).await;
    let too_long = "x".repeat(65);
    for bad in ["short", "../../etc/passwd", "has space 12345", too_long.as_str()] {
        let (status, body) = server.post(GENERATE, &req_body(&server, bad, Some("scripted"), &[])).await;
        assert_eq!(status, 400, "request_id {bad:?} is refused: {body}");
        assert!(body.to_string().contains("request_id"), "{body}");
    }
    assert!(entries(&log, "start:").is_empty(), "a refused request_id never starts an agent");
    assert!(!server.server.data_dir.join("git-scratch").exists(), "no scratch directory for a refused id");
}
