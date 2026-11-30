//! Shared test harness: starts the real app on a loopback port with a mock agent and a temporary data directory.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::print_stdout,
    missing_docs,
    clippy::assigning_clones
)]

pub mod mock;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use dirigent_server::app::{AppState, build_app};
use dirigent_server::config::ServerConfig;
use dirigent_server::startup::ensure_access_token;
use dirigent_store::Store;
use serde_json::Value;

use mock::MockDriver;

/// The access token every test server is configured with.
pub const TOKEN: &str = "test-token-for-acceptance-tests";

/// A running server for one test. The temporary directory is removed when this is dropped.
pub struct TestServer {
    pub addr: SocketAddr,
    pub data_dir: PathBuf,
    serve: tokio::task::JoinHandle<()>,
    dir: tempfile::TempDir,
}

impl TestServer {
    /// Starts a server on `127.0.0.1:0` with a mock agent `mock` (available) and `broken` (unavailable).
    pub async fn start() -> Self {
        Self::start_on(None).await
    }

    /// Starts a server on an existing data directory (used by the restart test).
    pub async fn start_on(dir: Option<tempfile::TempDir>) -> Self {
        let dir = dir.unwrap_or_else(|| tempfile::tempdir().expect("tempdir"));
        let data_dir = dir.path().to_path_buf();
        let mut config = ServerConfig::new(data_dir.clone());
        config.listen = SocketAddr::from(([127, 0, 0, 1], 0));
        config.access_token = Some(TOKEN.to_owned());
        let store = Store::open(&config.database_path()).expect("open store");
        ensure_access_token(&store, &config).expect("token");
        let agents: Vec<Arc<dyn dirigent_drivers::AgentDriver>> =
            vec![MockDriver::new("mock", true).arc(), MockDriver::new("broken", false).arc()];
        let state = AppState::new(config, store, agents);
        let app = build_app(state);
        let listener =
            tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let serve = tokio::spawn(async move {
            let _ = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await;
        });
        Self { addr, data_dir, serve, dir }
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
        let resp = self
            .http
            .post(format!("{}{path}", self.base))
            .header(dirigent_protocol::CSRF_HEADER, &self.csrf)
            .json(body)
            .send()
            .await
            .expect("request");
        let status = resp.status().as_u16();
        let value = resp.json::<Value>().await.unwrap_or(Value::Null);
        (status, value)
    }
}
