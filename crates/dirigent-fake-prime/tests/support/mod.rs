//! Raw JSONL test client for the fake daemon. Frames are `serde_json::Value`,
//! so the tests check the wire shape directly.

#![allow(clippy::expect_used, clippy::unwrap_used, dead_code)]

use std::collections::VecDeque;
use std::path::Path;
use std::time::Duration;

use dirigent_fake_prime::{FakePrime, FakePrimeHandle, Scenario};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

/// How long a test waits for one frame before it fails.
pub const WAIT: Duration = Duration::from_secs(5);

/// One client connection to the fake.
pub struct Client {
    lines: Lines<BufReader<OwnedReadHalf>>,
    write: OwnedWriteHalf,
    pending: VecDeque<Value>,
    seq: u64,
}

impl Client {
    /// Connects to the fake's socket.
    pub async fn connect(socket: &Path) -> Self {
        let stream = UnixStream::connect(socket).await.expect("connect to fake");
        let (read, write) = stream.into_split();
        Self { lines: BufReader::new(read).lines(), write, pending: VecDeque::new(), seq: 0 }
    }

    /// Next raw line from the socket, or `None` at end of stream.
    pub async fn next_line(&mut self) -> Option<String> {
        tokio::time::timeout(WAIT, self.lines.next_line())
            .await
            .expect("no frame within 5 s")
            .expect("read error")
    }

    /// Reads the next frame from the socket, skipping nothing.
    async fn wire(&mut self) -> Option<Value> {
        let line = self.next_line().await?;
        Some(serde_json::from_str(&line).expect("valid JSON frame"))
    }

    /// Next frame, buffered frames first.
    pub async fn frame(&mut self) -> Option<Value> {
        match self.pending.pop_front() {
            Some(value) => Some(value),
            None => self.wire().await,
        }
    }

    /// Waits for the first frame that matches; earlier frames are kept for later reads.
    pub async fn until(&mut self, pred: impl Fn(&Value) -> bool) -> Value {
        if let Some(i) = self.pending.iter().position(&pred) {
            return self.pending.remove(i).expect("buffered frame");
        }
        loop {
            let value = self.wire().await.expect("connection closed before match");
            if pred(&value) {
                return value;
            }
            self.pending.push_back(value);
        }
    }

    /// Writes one raw line, followed by a newline.
    pub async fn write_line(&mut self, line: &str) {
        let text = format!("{line}\n");
        self.write.write_all(text.as_bytes()).await.expect("write");
    }

    /// Sends a protocol-7 envelope and returns its id.
    pub async fn send(&mut self, command: Value) -> String {
        self.seq += 1;
        let id = format!("c_{}", self.seq);
        let envelope = json!({
            "type": "command",
            "id": id,
            "protocol": {"name": "prime-agent.daemon", "version": 7},
            "clientId": "test",
            "command": command,
        });
        self.write_line(&envelope.to_string()).await;
        id
    }

    /// Sends a command and returns its response; events that arrive first are kept.
    pub async fn request(&mut self, command: Value) -> Value {
        let id = self.send(command).await;
        self.until(|v| is_response(v, &id)).await
    }
}

/// Whether a frame is the response to envelope `id`.
pub fn is_response(v: &Value, id: &str) -> bool {
    v.get("type") == Some(&json!("response")) && v.get("id") == Some(&json!(id))
}

/// Starts a fake for `scenario` and connects a client after reading its hello.
pub async fn setup(scenario: Scenario) -> (FakePrimeHandle, Client) {
    let fake = FakePrime::start(scenario);
    let mut client = Client::connect(&fake.socket).await;
    client.frame().await.expect("daemon_hello");
    (fake, client)
}

/// Creates a resident session and returns its active id.
pub async fn create_session(client: &mut Client) -> String {
    let r =
        client.request(json!({"type": "create", "config": {"cwd": "/work"}, "lifecycle": "resident"})).await;
    r["data"]["activeSessionId"].as_str().expect("activeSessionId").to_string()
}

/// Attaches the client to a session and returns the attach response.
pub async fn attach(client: &mut Client, active: &str) -> Value {
    client
        .request(json!({
            "type": "attach",
            "activeSessionId": active,
            "capabilities": ["attach_snapshot", "event_sequence"],
        }))
        .await
}

/// Starts a turn with a plain follow-up prompt.
pub async fn prompt(client: &mut Client, active: &str, message: &str) -> Value {
    client
        .request(json!({
            "type": "prompt",
            "activeSessionId": active,
            "message": message,
            "streamingBehavior": "followUp",
        }))
        .await
}

/// Replaces every string equal to `hello` (the S1 prompt) with the `{text}` placeholder.
pub fn with_prompt_placeholder(v: &Value) -> Value {
    match v {
        Value::String(s) if s == "hello" => json!("{text}"),
        Value::Array(items) => Value::Array(items.iter().map(with_prompt_placeholder).collect()),
        Value::Object(map) => {
            Value::Object(map.iter().map(|(k, x)| (k.clone(), with_prompt_placeholder(x))).collect())
        }
        other => other.clone(),
    }
}

/// The `session_event` payloads of the recorded S1 turn, read from the T1 fixture,
/// from the prompt's response up to and including `agent_end`.
pub fn recorded_s1_events() -> Vec<Value> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../dirigent-prime/tests/fixtures/s1-basics.jsonl");
    let text = std::fs::read_to_string(path).expect("read T1 fixture s1-basics.jsonl");
    let frames: Vec<Value> =
        text.lines().map(|line| serde_json::from_str(line).expect("fixture line is JSON")).collect();
    let start = frames
        .iter()
        .position(|o| o["dir"] == "out" && o["frame"]["command"]["type"] == "prompt")
        .expect("prompt frame in fixture");
    let mut events = Vec::new();
    for o in &frames[start + 1..] {
        if o["dir"] != "in" || o["frame"]["type"] != "session_event" {
            continue;
        }
        let event = o["frame"]["event"].clone();
        let done = event["type"] == "agent_end";
        events.push(event);
        if done {
            break;
        }
    }
    events
}
