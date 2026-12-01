//! Rig for the Prime server tests: a fake Prime daemon, and server "nodes" that each run on their own tokio runtime so
//! a restart really ends every task and every daemon connection of the old server.

#![allow(clippy::expect_used, clippy::unwrap_used, dead_code)]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use dirigent_drivers::prime::{PrimeAgentConfig, PrimeDriver};
use dirigent_prime::wire::Command;
use dirigent_prime::{Endpoint, PrimeClient};
use dirigent_protocol::api::TranscriptResponse;
use dirigent_protocol::routes;
use dirigent_types::{AgentId, AgentInfo, AgentProtocol, SessionId, SessionState, TranscriptItem};
use serde_json::{Value, json};

use crate::support::{Client, TestOptions, TestServer};

/// Longest a test waits for one condition.
pub const LIMIT: Duration = Duration::from_secs(30);
/// Longest a whole test may run: several waits and a restart.
pub const TEST_LIMIT: Duration = Duration::from_secs(150);

/// One running server on its own runtime. Dropping or [`Node::stop`] ends all its tasks.
pub struct Node {
    pub server: TestServer,
    runtime: Rt,
}

/// The agent entry of the fake daemon.
fn info() -> AgentInfo {
    AgentInfo {
        id: AgentId::new("prime"),
        name: "Prime Agent".to_owned(),
        protocol: AgentProtocol::Prime,
        available: true,
        description: None,
        runtime: None,
    }
}

impl Node {
    /// Starts a server with one Prime agent `prime` on the fake's socket. `dir` reuses a data directory; `ttl`
    /// shortens the export token lifetime.
    pub async fn start(socket: &Path, dir: Option<tempfile::TempDir>, ttl: Option<Duration>) -> Self {
        let socket = socket.to_path_buf();
        tokio::task::spawn_blocking(move || {
            let runtime =
                tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
            let server = runtime.block_on(async move {
                let endpoint = Endpoint::new(socket, "/nonexistent/prime-agent".into());
                let mut config = PrimeAgentConfig::new(info(), endpoint);
                config.reconnect_deadline = Duration::from_secs(5);
                let agents: Vec<Arc<dyn dirigent_drivers::AgentDriver>> =
                    vec![Arc::new(PrimeDriver::new(config))];
                let configure: crate::support::ConfigureFn = Box::new(move |cfg| {
                    if let Some(ttl) = ttl {
                        cfg.export_token_ttl = ttl;
                    }
                });
                TestServer::start_with(TestOptions {
                    agents: Some(agents),
                    data_dir: dir,
                    configure: Some(configure),
                    ..TestOptions::default()
                })
                .await
            });
            Self { server, runtime: Rt(Some(runtime)) }
        })
        .await
        .expect("node thread")
    }

    /// Ends the server and every task it started; returns the data directory for the next node.
    pub fn stop(self) -> tempfile::TempDir {
        let Self { server, runtime } = self;
        let dir = server.shutdown();
        drop(runtime);
        dir
    }
}

/// A runtime that is shut down without waiting, so dropping it inside an async test never panics.
pub struct Rt(Option<tokio::runtime::Runtime>);

impl Drop for Rt {
    fn drop(&mut self) {
        if let Some(runtime) = self.0.take() {
            runtime.shutdown_background();
        }
    }
}

/// A paired client with helpers for the Prime tests.
pub struct Api {
    pub client: Client,
}

impl Api {
    pub async fn pair(server: &TestServer) -> Self {
        Self { client: Client::pair(server).await }
    }

    /// Creates a session on `prime` in `cwd`; returns its id.
    pub async fn create(&self, cwd: &Path) -> SessionId {
        let body = json!({ "agent_id": "prime", "cwd": cwd.display().to_string() });
        let (status, value) = self.client.post_json(routes::CREATE_SESSION, &body).await;
        assert_eq!(status, 200, "create: {value}");
        SessionId::new(value["id"].as_str().expect("id").to_owned())
    }

    pub async fn transcript(&self, id: &SessionId) -> TranscriptResponse {
        let (status, value) =
            self.client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
        assert_eq!(status, 200, "transcript: {value}");
        serde_json::from_value(value).expect("transcript response")
    }

    /// Polls the transcript until `pred` holds.
    pub async fn wait(
        &self,
        id: &SessionId,
        what: &str,
        pred: impl Fn(&TranscriptResponse) -> bool,
    ) -> TranscriptResponse {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        loop {
            let response = self.transcript(id).await;
            if pred(&response) {
                return response;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for {what}: {:?}",
                project(&response)
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    /// Waits until the session is idle.
    pub async fn idle(&self, id: &SessionId) -> TranscriptResponse {
        self.wait(id, "Idle", |t| t.session.state == SessionState::Idle).await
    }

    /// Sends a prompt and waits for the turn to end (a `user:` item and the session idle again afterwards).
    pub async fn prompt(&self, id: &SessionId, text: &str) -> u16 {
        let (status, _) =
            self.client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": text })).await;
        status
    }

    /// POST that returns the status and the error code (if any).
    pub async fn code(&self, path: &str, body: &Value) -> (u16, Option<String>) {
        let (status, value) = self.client.post_json(path, body).await;
        assert!(!value.is_null() || status < 400, "no JSON body for status {status}");
        (status, value["code"].as_str().map(str::to_owned))
    }
}

/// The items both sides hold, as `user:`, `agent:` and `tool:` strings.
pub fn project(response: &TranscriptResponse) -> Vec<String> {
    response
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

/// A client on the fake's socket, independent of any server.
pub async fn direct(socket: &Path) -> PrimeClient {
    PrimeClient::connect(Endpoint::new(socket.to_path_buf(), "/none".into()), "truth".into())
        .await
        .expect("client")
}

/// The fake's own transcript of `handle`, in the same projection.
pub async fn truth(socket: &Path, handle: &str) -> Vec<String> {
    let data = direct(socket)
        .await
        .request(Command::GetMessages { active_session_id: handle.to_owned() })
        .await
        .expect("get_messages");
    let mut out = Vec::new();
    for msg in data["messages"].as_array().cloned().unwrap_or_default() {
        match (msg["role"].as_str(), &msg["content"]) {
            (Some("user"), Value::String(text)) => out.push(format!("user:{text}")),
            (Some("assistant"), Value::String(text)) if !text.is_empty() => out.push(format!("agent:{text}")),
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

/// The Prime worker handle stored for a session.
pub fn handle_of(data_dir: &Path, id: &SessionId) -> String {
    let store = dirigent_store::Store::open(&data_dir.join("dirigent.sqlite3")).expect("open store");
    store.agent_binding(id).expect("binding").expect("a stored binding").handle.expect("a handle")
}

/// Commands of type `ty` the fake received.
pub fn received(fake: &dirigent_fake_prime::FakePrimeHandle, ty: &str) -> Vec<Value> {
    fake.received().into_iter().map(|e| e["command"].clone()).filter(|c| c["type"] == ty).collect()
}

/// A turn script: user echo, a hold of `hold_ms`, one assistant reply, the end.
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
