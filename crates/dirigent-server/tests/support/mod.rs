//! Shared test harness: starts the real app on a loopback port with a mock agent and a temporary data directory.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::print_stdout,
    missing_docs,
    clippy::assigning_clones
)]

pub mod accepting;
pub mod fake_xvfb;
pub mod forge_stub;
pub mod mock;
mod mock_turn;
pub mod orch_agent;
pub mod orch_fake;
pub mod orch_fixture;
pub mod orch_rig;
pub mod realtime;
pub mod sim_clock;
pub mod ws;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use dirigent_protocol::api::ApiError;
use dirigent_server::app::{AppState, build_app};
use dirigent_server::config::ServerConfig;
use dirigent_server::hub::EventHub;
use dirigent_server::startup::ensure_access_token;
use dirigent_store::Store;
use serde_json::Value;

use mock::MockDriver;

/// The access token every test server is configured with.
pub const TOKEN: &str = "test-token-for-acceptance-tests";

pub mod capabilities;

/// A change to the server configuration, applied before the server starts.
pub type ConfigureFn = Box<dyn FnOnce(&mut ServerConfig) + Send>;

/// What a test server is started with. `Default` gives the mock agents `mock` and `broken` and no settings.
#[derive(Default)]
pub struct TestOptions {
    /// Agents to offer. `None` means `mock` (available) and `broken` (unavailable).
    pub agents: Option<Vec<Arc<dyn dirigent_drivers::AgentDriver>>>,
    /// Settings document stored under key `app` before the server starts. `None` keeps the defaults.
    pub settings: Option<Value>,
    /// Data directory to start on (the restart test reuses one). `None` makes a new temporary directory.
    pub data_dir: Option<tempfile::TempDir>,
    /// Changes the server configuration before the server starts (history sources, switches).
    pub configure: Option<ConfigureFn>,
    /// Capability probes of the agents. `None` gives an empty registry.
    pub capabilities: Option<dirigent_server::capabilities_registry::CapabilityRegistry>,
    /// Clock of the scheduler. `None` is the system clock; a test passes a manual one and fires through `tick`.
    pub clock: Option<Arc<dyn dirigent_sched::scheduler::WallClock>>,
    /// Sender of the push notifier. `None` is the HTTP sender.
    pub push_sender: Option<Arc<dyn dirigent_sched::notify::PushSender>>,
    /// Resolver of push endpoint host names. `None` is the system resolver; a test passes a fixed one.
    pub resolver: Option<Arc<dyn dirigent_sched::notify::Resolver>>,
    /// Seams of the orchestration services (spawner, clock, merge port, container engine).
    pub orch: dirigent_server::orch_state::OrchSeams,
    /// Seams of the desktop service (gate, fake Xvfb, frame source).
    pub desktop: dirigent_server::routes::desktop::DesktopSeams,
}

impl TestOptions {
    /// Sets the scheduler's clock (see the `clock` field).
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn dirigent_sched::scheduler::WallClock>) -> Self {
        self.clock = Some(clock);
        self
    }

    /// Sets the push sender (see the `push_sender` field).
    #[must_use]
    pub fn with_push_sender(mut self, sender: Arc<dyn dirigent_sched::notify::PushSender>) -> Self {
        self.push_sender = Some(sender);
        self
    }
    /// Sets the push address resolver (see the `resolver` field).
    #[must_use]
    pub fn with_resolver(mut self, resolver: Arc<dyn dirigent_sched::notify::Resolver>) -> Self {
        self.resolver = Some(resolver);
        self
    }
}

/// A running server for one test. The temporary directory is removed when this is dropped.
pub struct TestServer {
    pub addr: SocketAddr,
    pub data_dir: PathBuf,
    /// The server's event hub, so a test can publish global events the way server features do.
    pub hub: Arc<EventHub>,
    /// The history service handle, so a test can wait for the first scan.
    pub history: Arc<dirigent_server::history::HistoryHandle>,
    /// The export store, so a test can count live download tokens.
    pub exports: Arc<dirigent_server::exports::ExportStore>,
    /// The git service, so a git test can read the trusted roots and watchers.
    pub git: Arc<dirigent_server::git::GitService>,
    /// The server state the app was built from; a test can call server functions with it.
    pub app: dirigent_server::app::AppState,
    serve: tokio::task::JoinHandle<()>,
    dir: tempfile::TempDir,
}

impl TestServer {
    /// Starts a server on `127.0.0.1:0` with a mock agent `mock` (available) and `broken` (unavailable).
    pub async fn start() -> Self {
        Self::start_with(TestOptions::default()).await
    }

    /// Starts a server on an existing data directory (used by the restart test).
    pub async fn start_on(dir: Option<tempfile::TempDir>) -> Self {
        Self::start_with(TestOptions { data_dir: dir, ..TestOptions::default() }).await
    }

    /// Starts a server with the given agents, settings and data directory.
    pub async fn start_with(options: TestOptions) -> Self {
        let dir = options.data_dir.unwrap_or_else(|| tempfile::tempdir().expect("tempdir"));
        let data_dir = dir.path().to_path_buf();
        let mut config = ServerConfig::new(data_dir.clone());
        config.listen = SocketAddr::from(([127, 0, 0, 1], 0));
        config.access_token = Some(TOKEN.to_owned());
        // Tests never read the real home: history stays off unless a test points it at synthetic stores.
        config.history_enabled = false;
        // The harness speaks plain HTTP on loopback, where a Secure cookie would not be sent back. Tests that
        // assert the Secure default opt in explicitly; production keeps `ServerConfig::new`'s default of `true`.
        config.secure_cookies = false;
        if let Some(configure) = options.configure {
            configure(&mut config);
        }
        let store = Store::open(&config.database_path()).expect("open store");
        ensure_access_token(&store, &config).expect("token");
        if let Some(settings) = &options.settings {
            store.set_setting("app", settings).expect("store settings");
        }
        let agents = options.agents.unwrap_or_else(|| {
            vec![MockDriver::new("mock", true).arc(), MockDriver::new("broken", false).arc()]
        });
        let capabilities = options.capabilities.unwrap_or_default();
        let seams = dirigent_server::app::Seams {
            clock: options.clock,
            push_sender: options.push_sender,
            resolver: options.resolver,
            orch: options.orch,
            desktop: options.desktop,
        };
        let state = AppState::new_with_seams(config, store, agents, capabilities, seams);
        let hub = Arc::clone(&state.hub);
        let history = Arc::clone(&state.history);
        let exports = Arc::clone(&state.exports);
        let git = Arc::clone(&state.git);
        let app = state.clone();
        let app_router = build_app(state);
        let listener =
            tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let serve = tokio::spawn(async move {
            let _ =
                axum::serve(listener, app_router.into_make_service_with_connect_info::<SocketAddr>()).await;
        });
        Self { addr, data_dir, hub, history, exports, git, app, serve, dir }
    }

    /// Stops accepting connections and returns the data directory, so a new server can start on the same data.
    pub fn shutdown(self) -> tempfile::TempDir {
        self.serve.abort();
        self.dir
    }

    /// Base URL, e.g. `http://127.0.0.1:port`.
    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    /// WebSocket URL of the event stream.
    pub fn ws_url(&self) -> String {
        format!("ws://{}{}", self.addr, dirigent_protocol::routes::EVENTS)
    }
}

/// A logged-in HTTP client with its CSRF token and session cookie.
pub struct Client {
    pub http: reqwest::Client,
    pub base: String,
    pub csrf: String,
    /// The `Cookie` header value for WebSocket requests, e.g. `dirigent_session=...`.
    pub cookie: String,
}

impl Client {
    /// Pairs with the server and fetches the CSRF token through bootstrap.
    pub async fn pair(server: &TestServer) -> Self {
        let http = reqwest::Client::builder().cookie_store(true).build().expect("client");
        let base = format!("http://{}", server.addr);
        let resp = http
            .post(format!("{base}{}", dirigent_protocol::routes::PAIR))
            .json(&serde_json::json!({ "token": TOKEN }))
            .send()
            .await
            .expect("pair");
        assert_eq!(resp.status(), 200, "pairing with the right token must succeed");
        let cookie = resp
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|v| v.split(';').next().filter(|p| p.starts_with("dirigent_session=")))
            .map(str::to_owned)
            .expect("session cookie");
        let mut client = Self { http, base, csrf: String::new(), cookie };
        let (_, boot) = client.post_json(dirigent_protocol::routes::BOOTSTRAP, &serde_json::json!({})).await;
        client.csrf = boot["csrf_token"].as_str().unwrap_or_default().to_owned();
        client
    }

    /// POST with the CSRF header and a JSON body; returns the status and parsed body.
    pub async fn post_json(&self, path: &str, body: &Value) -> (u16, Value) {
        let resp = self.post_raw(path, &[], Some(body.to_string().into_bytes()), "application/json").await;
        let status = resp.status().as_u16();
        let value = resp.json::<Value>().await.unwrap_or(Value::Null);
        (status, value)
    }

    /// POST with the CSRF header, extra headers and a raw body; returns the status and the raw bytes.
    pub async fn post_bytes(&self, path: &str, headers: &[(&str, &str)], body: Vec<u8>) -> (u16, Vec<u8>) {
        let resp = self.post_raw(path, headers, Some(body), "application/octet-stream").await;
        let status = resp.status().as_u16();
        (status, resp.bytes().await.map_or_else(|_| Vec::new(), |b| b.to_vec()))
    }

    /// GET; returns the status and the raw bytes.
    pub async fn get_bytes(&self, path: &str) -> (u16, Vec<u8>) {
        let resp = self.http.get(format!("{}{path}", self.base)).send().await.expect("request");
        let status = resp.status().as_u16();
        (status, resp.bytes().await.map_or_else(|_| Vec::new(), |b| b.to_vec()))
    }

    /// POST a JSON body; answers the status and the error body when the server refused it (`None` on success).
    pub async fn post_status(&self, path: &str, body: &Value) -> (reqwest::StatusCode, Option<ApiError>) {
        let resp = self.post_raw(path, &[], Some(body.to_string().into_bytes()), "application/json").await;
        let status = resp.status();
        if status.is_success() {
            return (status, None);
        }
        let error = resp.json::<ApiError>().await.ok();
        (status, error)
    }

    /// Sends a POST with the CSRF header, the given headers and an optional body of `content_type`.
    async fn post_raw(
        &self,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<Vec<u8>>,
        content_type: &str,
    ) -> reqwest::Response {
        let mut request =
            self.http.post(format!("{}{path}", self.base)).header(dirigent_protocol::CSRF_HEADER, &self.csrf);
        // A content type the caller passes replaces the default: `header` appends, and the server would read the
        // first of two `content-type` headers.
        let own_content_type = headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("content-type"));
        if !own_content_type {
            request = request.header(reqwest::header::CONTENT_TYPE, content_type);
        }
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        if let Some(body) = body {
            request = request.body(body);
        }
        request.send().await.expect("request")
    }
}
