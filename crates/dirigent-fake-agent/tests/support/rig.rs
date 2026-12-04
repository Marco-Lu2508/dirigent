//! A real server on loopback with one catalog agent (`demo`, the fake agent) and an in-memory container engine.
//! Everything is scoped to one temporary directory; nothing leaves the machine.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::doc_markdown, missing_docs)]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_server::agents_config::{AgentSpec, catalog_spec};
use dirigent_server::app::{AppState, build_app};
use dirigent_server::catalog::CatalogOptions;
use dirigent_server::config::ServerConfig;
use dirigent_server::startup::ensure_access_token;
use dirigent_store::Store;
use dirigent_types::LoginSpec;
use futures::StreamExt;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

use crate::fake_engine::{FakeEngine, FakeEngines};

const TOKEN: &str = "catalog-test-token-16+";
/// Longest wait for one event.
const WAIT: Duration = Duration::from_secs(20);

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

pub struct Rig {
    pub addr: SocketAddr,
    pub client: Client,
    pub engine: FakeEngine,
    /// The workspace sessions run in.
    pub work: PathBuf,
    /// The file the fake agent writes when it is signed in.
    pub state_file: PathBuf,
    _dir: tempfile::TempDir,
    _serve: tokio::task::JoinHandle<()>,
}

impl Rig {
    /// Starts the server. `scenario` is the fake agent's script; `{STATE}` in it becomes the sign-in state file.
    pub async fn start(scenario: &str) -> Self {
        Self::start_with(scenario, |_| {}).await
    }

    /// As [`Rig::start`], with `seed` run on the store before the server opens it.
    pub async fn start_with(scenario: &str, seed: impl FnOnce(&Store)) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let data = dir.path().join("data");
        let work = dir.path().join("work").canonicalize_or_create();
        std::fs::create_dir_all(&data).expect("data dir");
        let state_file = dir.path().join("signed-in");
        let script = dir.path().join("scenario.json");
        std::fs::write(&script, scenario.replace("{STATE}", &state_file.display().to_string()))
            .expect("script");
        let mut config = ServerConfig::new(data);
        config.listen = SocketAddr::from(([127, 0, 0, 1], 0));
        config.access_token = Some(TOKEN.to_owned());
        config.default_cwd = work.clone();
        let store = Store::open(&config.database_path()).expect("store");
        ensure_access_token(&store, &config).expect("token");
        seed(&store);
        let mut spec = catalog_spec(&AgentSpec {
            id: "demo".to_owned(),
            name: "Demo agent".to_owned(),
            command: env!("CARGO_BIN_EXE_dirigent-fake-agent").to_owned(),
            args: vec!["--script".to_owned(), script.display().to_string()],
            env: Vec::new(),
            description: None,
        });
        spec.auth.terminal = vec![
            LoginSpec {
                id: "terminal-login".to_owned(),
                label: "Sign in".to_owned(),
                args: vec!["--login".to_owned()],
                replace_launch_args: false,
                tui: false,
            },
            LoginSpec {
                id: "full-screen".to_owned(),
                label: "Full screen".to_owned(),
                args: Vec::new(),
                replace_launch_args: false,
                tui: true,
            },
        ];
        let engine = FakeEngine::default();
        let options = CatalogOptions {
            file_agents: vec![spec],
            engines: Some(Arc::new(FakeEngines(engine.clone()))),
            ..CatalogOptions::default()
        };
        let app = build_app(AppState::new_with_catalog(config, store, Vec::new(), options));
        let listener =
            tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let serve = tokio::spawn(async move {
            let _ = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await;
        });
        let client = Client::pair(addr).await;
        Self { addr, client, engine, work, state_file, _dir: dir, _serve: serve }
    }

    /// Opens the event stream; the first frame is the hello.
    pub async fn events(&self) -> Events {
        let url = format!("ws://{}{}", self.addr, routes::EVENTS);
        let mut request = url.into_client_request().expect("ws request");
        request.headers_mut().insert("cookie", self.client.cookie.parse().expect("cookie"));
        let (socket, _) = tokio_tungstenite::connect_async(request).await.expect("websocket");
        let mut events = Events { socket, seen: Vec::new(), pending: Vec::new() };
        assert_eq!(events.next().await["type"], "hello");
        events
    }

    /// Creates a session of `demo`; returns the status and the body.
    pub async fn create(&self, extra: Value) -> (u16, Value) {
        let mut body = json!({ "agent_id": "demo" });
        for (key, value) in extra.as_object().cloned().unwrap_or_default() {
            body[key] = value;
        }
        self.client.post(routes::CREATE_SESSION, &body).await
    }

    /// The transcript response of a session.
    pub async fn transcript(&self, sid: &str) -> Value {
        let (status, body) = self.client.post(routes::GET_TRANSCRIPT, &json!({ "session_id": sid })).await;
        assert_eq!(status, 200, "{body}");
        body
    }
}

trait CanonicalOrCreate {
    fn canonicalize_or_create(self) -> PathBuf;
}

impl CanonicalOrCreate for PathBuf {
    fn canonicalize_or_create(self) -> PathBuf {
        std::fs::create_dir_all(&self).expect("workspace");
        self.canonicalize().expect("canonical workspace")
    }
}

/// A paired HTTP client.
pub struct Client {
    http: reqwest::Client,
    base: String,
    csrf: String,
    pub cookie: String,
}

impl Client {
    async fn pair(addr: SocketAddr) -> Self {
        let http = reqwest::Client::builder().cookie_store(true).build().expect("client");
        let base = format!("http://{addr}");
        let resp = http
            .post(format!("{base}{}", routes::PAIR))
            .json(&json!({ "token": TOKEN }))
            .send()
            .await
            .expect("pair");
        assert_eq!(resp.status(), 200);
        let cookie = resp
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|v| {
                v.split(';').next().filter(|p| p.starts_with("dirigent_session=")).map(str::to_owned)
            })
            .expect("cookie");
        let mut client = Self { http, base, csrf: String::new(), cookie };
        let (status, boot) = client.post(routes::BOOTSTRAP, &json!({})).await;
        assert_eq!(status, 200);
        boot["csrf_token"].as_str().expect("csrf").clone_into(&mut client.csrf);
        client
    }

    /// POST with the CSRF header; returns the status and the parsed body.
    pub async fn post(&self, path: &str, body: &Value) -> (u16, Value) {
        let resp = self
            .http
            .post(format!("{}{path}", self.base))
            .header(CSRF_HEADER, &self.csrf)
            .json(body)
            .send()
            .await
            .expect("request");
        let status = resp.status().as_u16();
        (status, resp.json::<Value>().await.unwrap_or(Value::Null))
    }
}

/// The event WebSocket. Every wait names what it wants and gives up after 20 seconds.
pub struct Events {
    socket: Socket,
    /// Every frame read so far, for failure messages.
    pub seen: Vec<Value>,
    /// Frames read while waiting for another one; a later wait finds them here.
    pending: Vec<Value>,
}

impl Events {
    pub async fn next(&mut self) -> Value {
        let frame = tokio::time::timeout(WAIT, async {
            loop {
                match self.socket.next().await {
                    Some(Ok(Message::Text(text))) => {
                        return serde_json::from_str::<Value>(text.as_str()).expect("json");
                    }
                    Some(Ok(_)) => {}
                    other => panic!("event stream ended: {other:?}"),
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("no event within {WAIT:?}; seen: {:#?}", self.seen));
        self.seen.push(frame.clone());
        frame
    }

    /// Takes the first frame (earlier ones are kept for later waits) that `accept` approves, reading more when
    /// the frames kept so far hold none.
    async fn take(&mut self, accept: impl Fn(&Value) -> Option<Value>) -> Value {
        if let Some(at) = self.pending.iter().position(|frame| accept(frame).is_some()) {
            let frame = self.pending.remove(at);
            return accept(&frame).expect("accepted");
        }
        loop {
            let frame = self.next().await;
            match accept(&frame) {
                Some(data) => return data,
                None => self.pending.push(frame),
            }
        }
    }

    /// Takes the next session event of `session_id` and `kind` whose data satisfies `pred`. Events of other
    /// sessions are left alone, so a stale event of another session is never taken for this one.
    pub async fn session_event(
        &mut self,
        session_id: &str,
        kind: &str,
        pred: impl Fn(&Value) -> bool,
    ) -> Value {
        self.take(|msg| {
            let event = &msg["event"];
            let hit = msg["type"] == "event"
                && event["session_id"] == session_id
                && event["kind"]["type"] == kind
                && pred(&event["kind"]["data"]);
            hit.then(|| event["kind"]["data"].clone())
        })
        .await
    }

    /// Takes the next catalog event of `kind` (`login`, `agent`, ...) whose data satisfies `pred`.
    pub async fn catalog_event(&mut self, kind: &str, pred: impl Fn(&Value) -> bool) -> Value {
        self.take(|msg| {
            let event = &msg["event"];
            let hit = msg["type"] == "global"
                && event["type"] == "catalog"
                && event["data"]["type"] == kind
                && pred(&event["data"]["data"]);
            hit.then(|| event["data"]["data"].clone())
        })
        .await
    }
}

/// Collects what the server logs, so a test can prove that a secret never reached it.
#[derive(Clone, Default)]
pub struct LogCapture(Arc<Mutex<Vec<u8>>>);

impl LogCapture {
    /// Installs a global subscriber at TRACE level that writes here. Only the first call in a process takes effect.
    pub fn install() -> Self {
        let capture = Self::default();
        let writer = capture.clone();
        let _ = tracing_subscriber::fmt()
            .with_max_level(tracing_subscriber::filter::LevelFilter::TRACE)
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .try_init();
        capture
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

impl std::io::Write for LogCapture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
