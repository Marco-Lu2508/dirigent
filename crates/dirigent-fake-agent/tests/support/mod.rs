//! Raw JSON-RPC test helper: spawns the fake agent binary and speaks newline-delimited JSON-RPC 2.0 over its pipes.
#![allow(dead_code)]
// Test-only helper: `expect` is acceptable here, and JSON values are passed by value for call-site brevity.
#![allow(clippy::expect_used, clippy::needless_pass_by_value)]

pub mod acp;

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Longest time to wait for one message from the agent. The agent is a freshly spawned process, so on a loaded
/// machine its start-up alone can exceed a few seconds; this bound only fails a test that is really stuck.
const LINE_TIMEOUT: Duration = Duration::from_secs(10);

/// Path of a scenario file in `crates/dirigent-fake-agent/scenarios/`.
#[must_use]
pub fn scenario_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("scenarios").join(name)
}

/// A running fake agent process and its JSON-RPC pipes. The process is killed on drop.
pub struct FakeAgent {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    next_id: u64,
}

impl FakeAgent {
    /// Starts the binary, with `--script <path>` when a scenario is given.
    ///
    /// # Panics
    /// Panics if the binary cannot be started.
    #[must_use]
    pub fn spawn(script: Option<&Path>) -> Self {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_dirigent-fake-agent"));
        if let Some(path) = script {
            cmd.arg("--script").arg(path);
        }
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
        let mut child = cmd.spawn().expect("start dirigent-fake-agent");
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("piped stdout");
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Self { child, stdin, lines, next_id: 1 }
    }

    /// Sends a request with a fresh id and returns that id.
    pub fn send_request(&mut self, method: &str, params: Value) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.write(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        id
    }

    /// Sends a notification, which expects no reply.
    pub fn send_notification(&mut self, method: &str, params: Value) {
        self.write(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    /// Answers a request that the agent sent to the client.
    pub fn respond(&mut self, request_id: &Value, result: Value) {
        self.write(&json!({"jsonrpc": "2.0", "id": request_id, "result": result}));
    }

    /// Returns the next message from the agent. Panics on timeout or invalid JSON.
    pub fn next_message(&mut self) -> Value {
        match self.lines.recv_timeout(LINE_TIMEOUT) {
            Ok(line) => serde_json::from_str(&line)
                .unwrap_or_else(|e| panic!("invalid JSON from agent ({e}): {line}")),
            Err(RecvTimeoutError::Timeout) => {
                panic!("no message from agent within {LINE_TIMEOUT:?}")
            }
            Err(RecvTimeoutError::Disconnected) => panic!("agent closed its stdout"),
        }
    }

    /// Waits until the process exits and returns its exit code. Panics after the line timeout.
    pub fn wait_exit(&mut self) -> Option<i32> {
        let deadline = Instant::now() + LINE_TIMEOUT;
        loop {
            if let Some(status) = self.child.try_wait().expect("poll agent process") {
                return status.code();
            }
            assert!(Instant::now() < deadline, "agent did not exit");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Process id of the agent.
    #[must_use]
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Kills the agent process and reaps it.
    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn write(&mut self, value: &Value) {
        let mut line = value.to_string();
        line.push('\n');
        let stdin = self.stdin.as_mut().expect("stdin still open");
        stdin.write_all(line.as_bytes()).expect("write request to agent");
        stdin.flush().expect("flush request to agent");
    }
}

impl Drop for FakeAgent {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Returns `true` if `msg` is the response to request `id`.
#[must_use]
pub fn is_response_to(msg: &Value, id: u64) -> bool {
    msg.get("method").is_none() && msg.get("id") == Some(&json!(id))
}

/// The `method` of a message, if it has one.
#[must_use]
pub fn method(msg: &Value) -> Option<&str> {
    msg.get("method")?.as_str()
}

/// Sends a request, collects every message until its response, and answers agent requests with `on_request`.
///
/// Returns the response `result` and all messages seen before it.
///
/// # Panics
/// Panics on an error response or when the agent sends nothing within the timeout.
pub fn call_with(
    agent: &mut FakeAgent,
    method: &str,
    params: Value,
    mut on_request: impl FnMut(&mut FakeAgent, &Value),
) -> (Value, Vec<Value>) {
    let id = agent.send_request(method, params);
    let mut seen = Vec::new();
    loop {
        let msg = agent.next_message();
        if is_response_to(&msg, id) {
            assert!(msg.get("error").is_none(), "error response: {msg}");
            return (msg["result"].clone(), seen);
        }
        if method_of_request(&msg) {
            on_request(agent, &msg);
        }
        seen.push(msg);
    }
}

/// Sends a request and returns the whole response message, `result` or `error`, ignoring updates before it.
pub fn call_raw(agent: &mut FakeAgent, method: &str, params: Value) -> Value {
    let id = agent.send_request(method, params);
    loop {
        let msg = agent.next_message();
        if is_response_to(&msg, id) {
            return msg;
        }
    }
}

/// Like [`call_with`], but fails the test if the agent sends a request it did not expect.
pub fn call(agent: &mut FakeAgent, method: &str, params: Value) -> (Value, Vec<Value>) {
    call_with(agent, method, params, |_, req| panic!("unexpected agent request: {req}"))
}

/// Runs `initialize` and `session/new` and returns the session id.
pub fn start_session(agent: &mut FakeAgent) -> String {
    let (init, _) = call(agent, "initialize", json!({"protocolVersion": 1, "clientCapabilities": {}}));
    assert_eq!(init["protocolVersion"], json!(1), "protocol version");
    let (session, _) = call(agent, "session/new", json!({"cwd": "/tmp", "mcpServers": []}));
    session["sessionId"].as_str().expect("sessionId string").to_owned()
}

/// Sends a text prompt, answering agent requests with `on_request`.
pub fn prompt_with(
    agent: &mut FakeAgent,
    session: &str,
    text: &str,
    on_request: impl FnMut(&mut FakeAgent, &Value),
) -> (Value, Vec<Value>) {
    let params = json!({"sessionId": session, "prompt": [{"type": "text", "text": text}]});
    call_with(agent, "session/prompt", params, on_request)
}

/// Sends a text prompt; fails the test if the agent asks the client for anything.
pub fn prompt(agent: &mut FakeAgent, session: &str, text: &str) -> (Value, Vec<Value>) {
    prompt_with(agent, session, text, |_, req| panic!("unexpected agent request: {req}"))
}

/// The `sessionUpdate` kind of a `session/update` notification.
#[must_use]
pub fn update_kind(msg: &Value) -> Option<&str> {
    msg["params"]["update"]["sessionUpdate"].as_str()
}

/// Kinds of the `session/update` notifications in `msgs`, consecutive duplicates merged.
#[must_use]
pub fn update_kinds(msgs: &[Value]) -> Vec<&str> {
    let mut kinds: Vec<&str> = Vec::new();
    for kind in msgs.iter().filter_map(update_kind) {
        if kinds.last() != Some(&kind) {
            kinds.push(kind);
        }
    }
    kinds
}

/// Concatenated text of all `agent_message_chunk` updates in `msgs`.
#[must_use]
pub fn message_text(msgs: &[Value]) -> String {
    msgs.iter()
        .filter(|m| update_kind(m) == Some("agent_message_chunk"))
        .filter_map(|m| m["params"]["update"]["content"]["text"].as_str())
        .collect()
}

/// `true` for a request sent by the agent to the client (it has both `method` and `id`).
fn method_of_request(msg: &Value) -> bool {
    msg.get("method").is_some() && msg.get("id").is_some()
}
