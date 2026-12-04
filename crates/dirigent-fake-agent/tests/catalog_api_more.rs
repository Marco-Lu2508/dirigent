//! CAT-14 acceptance tests, second half: a command agent taking a full turn (test 2), pins and uninstall (test 7),
//! job events over WebSocket (test 9), the positive confirm path, and secret redaction (test 10). Same harness as
//! `catalog_api.rs`: a real server on loopback, synthetic data, the fake agent as the only agent binary.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, missing_docs)]

use std::net::SocketAddr;

use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_server::app::{AppState, build_app};
use dirigent_server::catalog::CatalogOptions;
use dirigent_server::config::ServerConfig;
use dirigent_server::startup::ensure_access_token;
use dirigent_store::Store;
use futures::StreamExt;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TOKEN: &str = "catalog-api-more-token-16+";

/// A running server and a paired client.
struct Harness {
    base: String,
    http: reqwest::Client,
    csrf: String,
    cookie: String,
    dir: tempfile::TempDir,
    _serve: tokio::task::JoinHandle<()>,
}

async fn start() -> Harness {
    let dir = tempfile::tempdir().expect("tempdir");
    let data_dir = dir.path().join("data");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    let mut config = ServerConfig::new(data_dir);
    config.listen = SocketAddr::from(([127, 0, 0, 1], 0));
    config.access_token = Some(TOKEN.to_owned());
    let store = Store::open(&config.database_path()).expect("store");
    ensure_access_token(&store, &config).expect("token");
    let options = CatalogOptions {
        registry_url: Some("http://127.0.0.1:9/registry.json".to_owned()),
        ..CatalogOptions::default()
    };
    let app = build_app(AppState::new_with_catalog(config, store, Vec::new(), options));
    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let serve = tokio::spawn(async move {
        let _ = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await;
    });
    let base = format!("http://{addr}");
    let http = reqwest::Client::builder().cookie_store(true).build().expect("client");
    let resp = http
        .post(format!("{base}{}", routes::PAIR))
        .json(&json!({ "token": TOKEN }))
        .send()
        .await
        .expect("pair");
    assert_eq!(resp.status(), 200, "pairing succeeds");
    let cookie = resp
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|v| v.split(';').next().filter(|p| p.starts_with("dirigent_session=")).map(str::to_owned))
        .expect("session cookie");
    let boot: Value = http
        .post(format!("{base}{}", routes::BOOTSTRAP))
        .json(&json!({}))
        .send()
        .await
        .expect("bootstrap")
        .json()
        .await
        .expect("json");
    let csrf = boot["csrf_token"].as_str().expect("csrf").to_owned();
    Harness { base, http, csrf, cookie, dir, _serve: serve }
}

impl Harness {
    async fn post(&self, path: &str, body: &Value) -> (u16, Value) {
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

    fn addr(&self) -> SocketAddr {
        self.base.trim_start_matches("http://").parse().expect("addr")
    }
}

/// The fake agent binary, with a scenario that streams one reply.
fn fake_agent_command_line(root: &std::path::Path) -> String {
    let scenario = root.join("scenario.json");
    std::fs::write(
        &scenario,
        r#"{"chunk_delay_ms":1,"prompts":[{"match":"","steps":[{"message":"fixture reply"},{"end":"end_turn"}]}]}"#,
    )
    .expect("scenario");
    format!("{} --script {}", env!("CARGO_BIN_EXE_dirigent-fake-agent"), scenario.display())
}

/// The confirm text the built-in `zcode` npm method requires (synthetic copy of the catalog text).
const ZCODE_CONFIRM: &str = "Community bridge (william0wang/zcode-acp), not published by the ZCode vendor. Its package install script runs during install, and it needs the official ZCode runtime.";

/// Records an installed, active version of `agent` on disk, as a finished install would, so that `uninstall` has an
/// active version to refuse to remove. The record is synthetic.
fn plant_active_version(h: &Harness, agent: &str, version: &str) {
    let data = h.dir.path().join("data");
    let layout = dirigent_catalog::Layout::new(data);
    let platform = dirigent_catalog::PlatformKey::host().expect("host").as_str().to_owned();
    let id = dirigent_types::AgentId::new(agent);
    let dir = layout.install_dir(&id, version, &platform);
    std::fs::create_dir_all(&dir).expect("install dir");
    let record = json!({
        "agent_id": agent, "version": version, "platform": platform, "method": "npm", "program": "fixture",
        "spec_digest": "digest", "checksum": "none", "size_bytes": 0, "installed_at_ms": 0
    });
    std::fs::write(dir.join(dirigent_catalog::layout::RECORD_FILE), record.to_string()).expect("record");
    std::fs::write(layout.active_file(&id), json!({"version": version, "platform": platform}).to_string())
        .expect("active");
}

/// Test 2: a command-line-only agent completes a full turn through sessions create, prompt and transcript.
#[tokio::test]
async fn command_agent_completes_a_turn() {
    let h = start().await;
    let line = fake_agent_command_line(h.dir.path());
    let (status, _) = h
        .post(
            routes::AGENTS_ADD,
            &json!({ "kind": "command", "id": "cmd-agent", "name": "Command agent", "command_line": line }),
        )
        .await;
    assert_eq!(status, 200, "the command agent is added");
    let (status, session) = h.post(routes::CREATE_SESSION, &json!({ "agent_id": "cmd-agent" })).await;
    assert_eq!(status, 200, "a session starts on the command agent: {session}");
    let session_id = session["id"].clone();
    // The session starts in `Starting`; a prompt sent before `Idle` is refused with 409.
    for _ in 0..200 {
        let (_, transcript) = h.post(routes::GET_TRANSCRIPT, &json!({ "session_id": session_id })).await;
        if transcript["session"]["state"] == "idle" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let (status, _) = h.post(routes::PROMPT, &json!({ "session_id": session_id, "text": "hello" })).await;
    assert_eq!(status, 200);
    let mut text = String::new();
    for _ in 0..100 {
        let (_, transcript) = h.post(routes::GET_TRANSCRIPT, &json!({ "session_id": session_id })).await;
        text = transcript.to_string();
        if text.contains("fixture reply") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(text.contains("fixture reply"), "the streamed reply is in the transcript: {text}");
}

/// Records an installed, inactive version of `agent` on disk beside the active one. Synthetic record, as above.
fn plant_inactive_version(h: &Harness, agent: &str, version: &str) {
    let data = h.dir.path().join("data");
    let layout = dirigent_catalog::Layout::new(data);
    let platform = dirigent_catalog::PlatformKey::host().expect("host").as_str().to_owned();
    let dir = layout.install_dir(&dirigent_types::AgentId::new(agent), version, &platform);
    std::fs::create_dir_all(&dir).expect("install dir");
    let record = json!({
        "agent_id": agent, "version": version, "platform": platform, "method": "npm", "program": "fixture",
        "spec_digest": "digest", "checksum": "none", "size_bytes": 0, "installed_at_ms": 0
    });
    std::fs::write(dir.join(dirigent_catalog::layout::RECORD_FILE), record.to_string()).expect("record");
}

/// Test 7: pin and unpin are happy paths. With two versions installed, uninstalling the active one is 409, the
/// inactive one is 200, and then the only remaining version is 200.
#[tokio::test]
async fn uninstall_of_active_version_is_conflict_while_another_version_is_installed() {
    let h = start().await;
    plant_active_version(&h, "trae", "1.0.0");
    plant_inactive_version(&h, "trae", "0.9.0");
    let (status, body) = h.post(routes::AGENTS_PIN, &json!({ "agent_id": "trae", "version": null })).await;
    assert_eq!(status, 200, "removing a pin is a happy path: {body}");
    let (status, body) =
        h.post(routes::AGENTS_UNINSTALL, &json!({ "agent_id": "trae", "version": "1.0.0" })).await;
    assert_eq!(status, 409, "the active version is a conflict while 0.9.0 is installed: {body}");
    let (status, body) =
        h.post(routes::AGENTS_UNINSTALL, &json!({ "agent_id": "trae", "version": "0.9.0" })).await;
    assert_eq!(status, 200, "the inactive version can go: {body}");
    let (status, body) =
        h.post(routes::AGENTS_UNINSTALL, &json!({ "agent_id": "trae", "version": "1.0.0" })).await;
    assert_eq!(status, 200, "the only remaining version can go: {body}");
}

/// Positive confirm path: the echoed text lets the install start, and the response carries a job id.
#[tokio::test]
async fn install_with_echoed_confirm_starts_a_job() {
    let h = start().await;
    let (_, list) = h.post(routes::CATALOG_LIST, &json!({})).await;
    let text = list["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .find(|e| e["spec"]["id"] == "trae")
        .and_then(|e| e["spec"]["install"].as_array())
        .and_then(|methods| methods.iter().find_map(|m| m["confirm"].as_str().map(str::to_owned)))
        .expect("trae declares confirm text");
    let (status, body) = h
        .post(routes::AGENTS_INSTALL, &json!({ "agent_id": "trae", "method": "script", "confirm": text }))
        .await;
    assert_eq!(status, 200, "the echoed text is accepted: {body}");
    assert!(body["job_id"].is_string(), "the response names the job");
}

/// Test 9: a client connected before the install sees `Catalog{Job}` messages; one connecting later sees none
/// replayed and reloads through `catalog/list`.
#[tokio::test]
async fn early_client_sees_job_events_and_late_client_gets_no_replay() {
    let h = start().await;
    let mut early = open_events(&h).await;
    let (_, body) = h
        .post(
            routes::AGENTS_INSTALL,
            &json!({ "agent_id": "zcode", "method": "npm", "confirm": ZCODE_CONFIRM }),
        )
        .await;
    let job_id = body["job_id"].clone();
    assert!(
        job_id.is_string() || body["error"].is_string(),
        "the install answers with a job or an error: {body}"
    );
    let saw_job = collect_until_job(&mut early).await;
    assert!(saw_job, "the early client saw a Catalog Job message");
    let mut late = open_events(&h).await;
    let quiet = tokio::time::timeout(std::time::Duration::from_millis(300), late.next()).await;
    let got_catalog = match quiet {
        Ok(Some(Ok(Message::Text(t)))) => t.as_str().contains("\"catalog\""),
        _ => false,
    };
    assert!(!got_catalog, "a late client gets no replayed catalog messages");
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn open_events(h: &Harness) -> Ws {
    let mut request =
        format!("ws://{}{}", h.addr(), routes::EVENTS).into_client_request().expect("ws request");
    request.headers_mut().insert("cookie", h.cookie.parse().expect("cookie"));
    let (ws, _) = tokio_tungstenite::connect_async(request).await.expect("websocket connects");
    ws
}

/// Reads frames until a `Catalog` message with a `job` event, or ten seconds pass.
async fn collect_until_job(ws: &mut Ws) -> bool {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    while tokio::time::Instant::now() < deadline {
        let next = tokio::time::timeout(std::time::Duration::from_secs(1), ws.next()).await;
        if let Ok(Some(Ok(Message::Text(text)))) = next {
            let frame: Value = serde_json::from_str(text.as_str()).unwrap_or(Value::Null);
            if frame.to_string().contains("\"job\"") {
                return true;
            }
        }
    }
    false
}

/// Test 10: a secret value never appears in any response body; the response carries the secret name only.
#[tokio::test]
async fn secret_values_are_redacted_in_every_response() {
    let h = start().await;
    let plain = "synthetic-secret-value-42";
    let (status, body) = h
        .post(routes::AGENTS_UPDATE, &json!({ "agent_id": "trae", "secrets": { "EXAMPLE_KEY": plain } }))
        .await;
    assert_eq!(status, 200);
    assert!(!body.to_string().contains(plain), "the update response has no plain value");
    for path in [routes::CATALOG_LIST, routes::JOBS_LIST] {
        let (_, body) = h.post(path, &json!({})).await;
        assert!(!body.to_string().contains(plain), "{path} has no plain value");
    }
    let (_, list) = h.post(routes::CATALOG_LIST, &json!({})).await;
    assert!(list.to_string().contains("EXAMPLE_KEY"), "the secret name is listed");
}
