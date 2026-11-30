//! Shared rig for the Prime driver tests: a fake daemon, a driver on its socket, and a session reader that keeps
//! every event it saw.

#![allow(clippy::expect_used, clippy::unwrap_used, dead_code)]

use std::time::Duration;

use dirigent_drivers::prime::{PrimeAgentConfig, PrimeDriver};
use dirigent_drivers::{AgentDriver, DriverError, Reply, SessionCommand, SessionHandle, StartSession};
use dirigent_fake_prime::{FakePrime, FakePrimeHandle, Scenario};
use dirigent_prime::wire::Command;
use dirigent_prime::{Endpoint, PrimeClient};
use dirigent_types::{
    AgentId, AgentInfo, AgentProtocol, SessionEventKind, SessionState, Transcript, TranscriptItem,
};
use serde_json::{Value, json};
use tokio::sync::oneshot;

/// How long a test waits for one event.
pub const WAIT: Duration = Duration::from_secs(10);

/// Command types that would stop the daemon; the driver must never send one.
const STOP_COMMANDS: [&str; 3] = [concat!("shut", "down"), "stop", concat!("daemon_", "shut", "down")];

/// A fake daemon with a driver connected to it.
pub struct Rig {
    pub fake: FakePrimeHandle,
    pub driver: PrimeDriver,
    pub cwd: tempfile::TempDir,
}

/// The agent entry the tests use.
pub fn info() -> AgentInfo {
    AgentInfo {
        id: AgentId::new("prime"),
        name: "Prime Agent".to_owned(),
        protocol: AgentProtocol::Prime,
        available: true,
        description: None,
        runtime: None,
    }
}

/// A rig with the given scenario and a 2 s reconnect deadline. The endpoint never spawns a daemon.
pub fn rig(scenario: Scenario) -> Rig {
    let fake = FakePrime::start(scenario);
    let endpoint = Endpoint::new(fake.socket.clone(), "/nonexistent/prime-agent".into());
    let mut config = PrimeAgentConfig::new(info(), endpoint);
    config.reconnect_deadline = Duration::from_secs(2);
    Rig { fake, driver: PrimeDriver::new(config), cwd: tempfile::tempdir().expect("cwd") }
}

impl Rig {
    /// Starts a fresh session in the rig's working directory.
    pub async fn start(&self) -> Session {
        self.start_with(StartSession::new(self.cwd.path())).await
    }

    /// Starts a session with explicit parameters.
    pub async fn start_with(&self, params: StartSession) -> Session {
        let handle = self.driver.start_session(params).await.expect("start session");
        Session { handle, log: Vec::new(), read: 0 }
    }

    /// Every command the fake received with this type.
    pub fn received(&self, ty: &str) -> Vec<Value> {
        self.fake.received().into_iter().map(|e| e["command"].clone()).filter(|c| c["type"] == ty).collect()
    }

    /// Asserts acceptance test 19 for this rig, then stops the fake.
    pub fn finish(self) {
        let types: Vec<String> = self
            .fake
            .received()
            .iter()
            .filter_map(|e| e["command"]["type"].as_str().map(str::to_owned))
            .collect();
        for stop in STOP_COMMANDS {
            assert!(!types.iter().any(|t| t == stop), "the driver sent `{stop}`: {types:?}");
        }
        self.fake.stop();
    }

    /// The fake's transcript of `handle`, read over a separate connection, projected like [`project`].
    pub async fn truth(&self, handle: &str) -> Vec<String> {
        let client =
            PrimeClient::connect(Endpoint::new(self.fake.socket.clone(), "/none".into()), "truth".into())
                .await
                .expect("truth client");
        let data = client
            .request(Command::GetMessages { active_session_id: handle.to_owned() })
            .await
            .expect("get_messages");
        let mut out = Vec::new();
        for msg in data["messages"].as_array().cloned().unwrap_or_default() {
            match (msg["role"].as_str(), &msg["content"]) {
                (Some("user"), Value::String(text)) => out.push(format!("user:{text}")),
                (Some("assistant"), Value::String(text)) if !text.is_empty() => {
                    out.push(format!("agent:{text}"));
                }
                (Some("assistant"), Value::Array(blocks)) => {
                    for block in blocks {
                        match block["type"].as_str() {
                            Some("text") => out.push(format!("agent:{}", block["text"].as_str().unwrap())),
                            Some("toolCall") => out.push(format!("tool:{}", block["id"].as_str().unwrap())),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }
}

/// Folds `events` and projects the items that the fake's transcript also holds.
pub fn project(events: &[SessionEventKind]) -> Vec<String> {
    let mut transcript = Transcript::new();
    for event in events {
        transcript.apply(event);
    }
    transcript
        .items
        .iter()
        .filter_map(|item| match item {
            TranscriptItem::UserMessage { text, .. } => Some(format!("user:{text}")),
            TranscriptItem::AgentMessage { text, .. } => Some(format!("agent:{text}")),
            TranscriptItem::ToolCall(call) => Some(format!("tool:{}", call.id.as_str())),
            _ => None,
        })
        .collect()
}

/// A started session and every event read from it so far.
pub struct Session {
    pub handle: SessionHandle,
    pub log: Vec<SessionEventKind>,
    read: usize,
}

impl Session {
    /// The next event, or `None` when the channel closed.
    pub async fn next(&mut self) -> Option<SessionEventKind> {
        let event =
            tokio::time::timeout(WAIT, self.handle.events.recv()).await.expect("no event within 10 s")?;
        self.log.push(event.clone());
        Some(event)
    }

    /// Reads until an event matches and returns it.
    pub async fn until(&mut self, pred: impl Fn(&SessionEventKind) -> bool) -> SessionEventKind {
        loop {
            let event = self.next().await.expect("events ended before the match");
            if pred(&event) {
                return event;
            }
        }
    }

    /// Reads until the session reports `state`.
    pub async fn until_state(&mut self, state: &SessionState) {
        self.until(|e| matches!(e, SessionEventKind::StateChanged(s) if s == state)).await;
    }

    /// Reads until the events end; returns them all.
    pub async fn drain_to_end(&mut self) -> Vec<SessionEventKind> {
        while self.next().await.is_some() {}
        self.log.clone()
    }

    /// Events read since the last call.
    pub fn fresh(&mut self) -> Vec<SessionEventKind> {
        let out = self.log[self.read..].to_vec();
        self.read = self.log.len();
        out
    }

    /// Sends a command with a reply channel and waits for the answer.
    pub async fn ask<T>(&self, make: impl FnOnce(Reply<T>) -> SessionCommand) -> Result<T, DriverError> {
        let (reply, answer) = oneshot::channel();
        self.handle.commands.send(make(reply)).await.expect("session alive");
        tokio::time::timeout(WAIT, answer).await.expect("no answer within 10 s").expect("answered")
    }

    /// Sends a text prompt.
    pub async fn prompt(&self, text: &str) -> Result<(), DriverError> {
        let text = text.to_owned();
        self.ask(|accepted| SessionCommand::Prompt { text, accepted }).await
    }

    /// Sends a command without a reply channel.
    pub async fn send(&self, command: SessionCommand) {
        self.handle.commands.send(command).await.expect("session alive");
    }

    /// The Prime worker id the session is bound to, from its latest `AgentBound`.
    pub fn bound_handle(&self) -> String {
        self.log
            .iter()
            .rev()
            .find_map(|e| match e {
                SessionEventKind::AgentBound(b) => b.handle.clone(),
                _ => None,
            })
            .expect("an AgentBound event")
    }

    /// States in the order they were reported.
    pub fn states(&self) -> Vec<SessionState> {
        self.log
            .iter()
            .filter_map(|e| match e {
                SessionEventKind::StateChanged(s) => Some(s.clone()),
                _ => None,
            })
            .collect()
    }
}

/// A turn script: the user echo, an optional hold, then one assistant reply and the end. `ts` keeps message
/// timestamps increasing, so snapshot catch-up can tell old from new.
pub fn turn(reply: &str, ts: u64, hold_ms: u64) -> Vec<Value> {
    vec![
        json!({"type": "agent_start"}),
        json!({"type": "message_start", "message": {"role": "user", "content": "{text}", "timestamp": ts}}),
        json!({"type": "message_end", "message": {"role": "user", "content": "{text}", "timestamp": ts}}),
        json!({"type": "message_start", "message": {"role": "assistant", "content": ""}, "delayMs": hold_ms}),
        json!({"type": "message_end", "message": {"role": "assistant", "content": reply, "timestamp": ts + 1}}),
        json!({"type": "agent_end", "messages": []}),
    ]
}

/// A scenario whose prompts play `turns` in order.
pub fn scenario(turns: Vec<Vec<Value>>) -> Scenario {
    Scenario { turns, ..Scenario::default() }
}
