//! Starts the real `dirigent-server` app in-process on loopback and talks to it over HTTP and WebSocket, the same way
//! the server's acceptance tests do.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, bail};
use dirigent_drivers::AgentDriver;
use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_server::app::{AppState, build_app};
use dirigent_server::config::ServerConfig;
use dirigent_server::startup::ensure_access_token;
use dirigent_store::Store;
use serde_json::Value;
use tokio::task::JoinHandle;

use crate::cold_start::BENCH_TOKEN;

/// A server running in this process. Dropping it stops the listener.
pub struct Running {
    /// The bound loopback address.
    pub addr: SocketAddr,
    serve: JoinHandle<()>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.serve.abort();
    }
}

/// Starts the app on `data_dir` with the given agents, listening on `127.0.0.1:0`.
///
/// # Errors
///
/// Fails if the store cannot be opened, the token cannot be set up, or the listener cannot bind.
pub async fn start(data_dir: &Path, agents: Vec<Arc<dyn AgentDriver>>) -> anyhow::Result<Running> {
    let mut config = ServerConfig::new(data_dir.to_path_buf());
    config.listen = SocketAddr::from(([127, 0, 0, 1], 0));
    config.access_token = Some(BENCH_TOKEN.to_owned());
    // In-process bench servers (latency, git_server) do not test history; keep the host's real agent stores out
    // of their background threads and RSS.
    config.history_enabled = false;
    let store = Store::open(&config.database_path()).context("cannot open the bench store")?;
    ensure_access_token(&store, &config).map_err(|e| anyhow::anyhow!("cannot set up the token: {e}"))?;
    let app = build_app(AppState::new(config, store, agents));
    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .context("cannot bind a loopback port")?;
    let addr = listener.local_addr().context("no local address")?;
    let serve = tokio::spawn(async move {
        let _ = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await;
    });
    Ok(Running { addr, serve })
}

/// A paired HTTP client: the session cookie and the CSRF token from bootstrap.
pub struct Client {
    http: reqwest::Client,
    base: String,
    csrf: String,
    cookie: String,
}

impl Client {
    /// Pairs with the server at `addr` and fetches the CSRF token through bootstrap.
    ///
    /// # Errors
    ///
    /// Fails if pairing is refused, no session cookie comes back, or bootstrap does not answer.
    pub async fn pair(addr: SocketAddr) -> anyhow::Result<Self> {
        let http = reqwest::Client::new();
        let base = format!("http://{addr}");
        let resp = http
            .post(format!("{base}{}", routes::PAIR))
            .json(&serde_json::json!({ "token": BENCH_TOKEN }))
            .send()
            .await
            .context("pair request failed")?;
        if resp.status() != reqwest::StatusCode::OK {
            bail!("pairing answered {}", resp.status());
        }
        let cookie = resp
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|v| v.split(';').next().filter(|p| p.starts_with("dirigent_session=")))
            .map(str::to_owned)
            .context("pairing set no session cookie")?;
        let mut client = Self { http, base, csrf: String::new(), cookie };
        let (status, boot) = client.call(routes::BOOTSTRAP, &serde_json::json!({})).await?;
        if status != 200 {
            bail!("bootstrap answered {status}");
        }
        boot["csrf_token"].as_str().unwrap_or_default().clone_into(&mut client.csrf);
        Ok(client)
    }

    /// The `Cookie` header value for WebSocket requests.
    #[must_use]
    pub fn cookie(&self) -> &str {
        &self.cookie
    }

    /// POSTs `body` to `path` with the session cookie and CSRF header; returns the response.
    ///
    /// # Errors
    ///
    /// Fails if the request cannot be sent.
    pub async fn post(&self, path: &str, body: &Value) -> anyhow::Result<reqwest::Response> {
        self.http
            .post(format!("{}{path}", self.base))
            .header(reqwest::header::COOKIE, &self.cookie)
            .header(CSRF_HEADER, &self.csrf)
            .json(body)
            .send()
            .await
            .with_context(|| format!("POST {path} failed"))
    }

    /// POSTs `body` to `path` and returns the status and parsed JSON body (`Null` when not JSON).
    ///
    /// # Errors
    ///
    /// Fails if the request cannot be sent.
    pub async fn call(&self, path: &str, body: &Value) -> anyhow::Result<(u16, Value)> {
        let resp = self.post(path, body).await?;
        let status = resp.status().as_u16();
        let value = resp.json::<Value>().await.unwrap_or(Value::Null);
        Ok((status, value))
    }
}
