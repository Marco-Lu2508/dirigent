//! CAT-14 acceptance test 3: the registry flow. `catalog/refresh`, `catalog/registry` (with `runs_here`),
//! `agents/add{registry}`, `agents/install`, job events over WebSocket, status Ready, then a session turn. The registry
//! JSON and the archive are served by two fixture servers on 127.0.0.1; the archive holds the fake agent binary.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, missing_docs)]

use std::net::SocketAddr;
use std::time::Duration;

use dirigent_catalog::PlatformKey;
use dirigent_catalog::testkit::{Entry, FixtureServer, Route, build_tar_gz};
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

const TOKEN: &str = "catalog-api-registry-token-16+";
const REGISTRY_ID: &str = "reg-agent";
const SCENARIO: &str = r#"{"chunk_delay_ms":1,"prompts":[{"match":"","steps":[{"message":"fixture reply"},{"end":"end_turn"}]}]}"#;

struct Harness {
    base: String,
    http: reqwest::Client,
    csrf: String,
    cookie: String,
    dir: tempfile::TempDir,
    _archive: FixtureServer,
    _registry: FixtureServer,
    _serve: tokio::task::JoinHandle<()>,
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

/// Starts the archive server, the registry server, and the catalog server that reads the registry from it.
async fn start() -> Harness {
    start_with_mirror_flag(true).await
}

/// Like [`start`], with `catalog.mirror.allow_http` set to `allow_http` before the server starts.
async fn start_with_mirror_flag(allow_http: bool) -> Harness {
    let dir = tempfile::tempdir().expect("tempdir");
    let data_dir = dir.path().join("data");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    let scenario = dir.path().join("scenario.json");
    std::fs::write(&scenario, SCENARIO).expect("scenario");
    let binary = std::fs::read(env!("CARGO_BIN_EXE_dirigent-fake-agent")).expect("fake agent binary");
    let archive_bytes = build_tar_gz(&[
        Entry::Dir { name: "agent-1.0.0".to_owned() },
        Entry::Dir { name: "agent-1.0.0/bin".to_owned() },
        Entry::File { name: "agent-1.0.0/bin/fake-agent".to_owned(), data: binary, mode: 0o755 },
    ]);
    let archive = FixtureServer::start(vec![("/agent.tar.gz".to_owned(), Route::Body(archive_bytes))])
        .await
        .expect("archive server");
    let host = PlatformKey::host().expect("host").as_str().to_owned();
    let registry_doc = json!({
        "version": "1.0.0",
        "extensions": [],
        "agents": [{
            "id": REGISTRY_ID, "name": "Registry agent", "version": "1.0.0", "description": "Synthetic fixture",
            "repository": "https://example.invalid/repo", "license": "MIT",
            "distribution": { "binary": { host: {
                "archive": format!("{}/agent.tar.gz", archive.base()),
                "cmd": "agent-1.0.0/bin/fake-agent",
                "args": ["--script", scenario.display().to_string()]
            } } }
        }]
    });
    let registry = FixtureServer::start(vec![(
        "/registry.json".to_owned(),
        Route::Body(registry_doc.to_string().into_bytes()),
    )])
    .await
    .expect("registry server");

    let mut config = ServerConfig::new(data_dir);
    config.listen = SocketAddr::from(([127, 0, 0, 1], 0));
    config.access_token = Some(TOKEN.to_owned());
    let store = Store::open(&config.database_path()).expect("store");
    ensure_access_token(&store, &config).expect("token");
    store.set_setting("catalog.mirror", &json!({ "allow_http": allow_http })).expect("mirror setting");
    let options = CatalogOptions {
        registry_url: Some(format!("{}/registry.json", registry.base())),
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
    Harness { base, http, csrf, cookie, dir, _archive: archive, _registry: registry, _serve: serve }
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
async fn saw_job_event(ws: &mut Ws) -> bool {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while tokio::time::Instant::now() < deadline {
        let next = tokio::time::timeout(Duration::from_secs(1), ws.next()).await;
        if let Ok(Some(Ok(Message::Text(text)))) = next {
            let frame: Value = serde_json::from_str(text.as_str()).unwrap_or(Value::Null);
            if frame.to_string().contains("\"job\"") {
                return true;
            }
        }
    }
    false
}

/// With `catalog.mirror.allow_http` off, the http loopback URL of the registry agent is refused as before.
#[tokio::test]
async fn registry_add_with_http_loopback_is_refused_when_mirror_flag_is_off() {
    let h = start_with_mirror_flag(false).await;
    let (refresh_status, _) = h.post(routes::CATALOG_REFRESH, &json!({})).await;
    assert_eq!(refresh_status, 200);
    let (status, body) = h
        .post(
            routes::AGENTS_ADD,
            &json!({ "kind": "registry", "registry_id": REGISTRY_ID, "accept_unverified": true }),
        )
        .await;
    assert_eq!(status, 400, "http loopback is refused without the flag: {body}");
    assert!(body.to_string().contains("URL must be https"), "the 400 names the rule: {body}");
}

/// Test 3: refresh, registry listing with `runs_here`, add from the registry, install, job events, Ready, a turn.
#[tokio::test]
async fn registry_flow_installs_and_runs_a_turn() {
    let h = start().await;
    let mut events = open_events(&h).await;

    let (status, refresh) = h.post(routes::CATALOG_REFRESH, &json!({})).await;
    assert_eq!(status, 200, "refresh answers 200: {refresh}");
    assert_eq!(refresh["offline"], false, "the local registry is reachable: {refresh}");

    let (status, listing) = h.post(routes::CATALOG_REGISTRY, &json!({})).await;
    assert_eq!(status, 200);
    let agents = listing["agents"].as_array().expect("agents");
    let entry =
        agents.iter().find(|a| a["registry_id"] == REGISTRY_ID).expect("the registry agent is listed");
    assert_eq!(entry["runs_here"], true, "a binary for this platform means it runs here: {entry}");

    let (status, body) = h
        .post(
            routes::AGENTS_ADD,
            &json!({ "kind": "registry", "registry_id": REGISTRY_ID, "accept_unverified": true }),
        )
        .await;
    assert_eq!(status, 200, "the registry agent is added: {body}");

    // The fixture archive publishes no checksum, so the install needs `accept_unverified`, as the UI sends it.
    let install = json!({ "agent_id": REGISTRY_ID, "accept_unverified": true, "confirm": REGISTRY_ID });
    let (status, body) = h.post(routes::AGENTS_INSTALL, &install).await;
    assert_eq!(status, 200, "the install starts: {body}");
    assert!(body["job_id"].is_string(), "the response names the job");
    assert!(saw_job_event(&mut events).await, "the connected client sees a Catalog Job message");

    let mut ready = false;
    for _ in 0..300 {
        let (_, list) = h.post(routes::CATALOG_LIST, &json!({})).await;
        let entry = list["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .find(|e| e["spec"]["id"] == REGISTRY_ID)
            .cloned()
            .unwrap_or(Value::Null);
        if entry["status"].to_string().to_lowercase().contains("ready") {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (_, jobs) = h.post(routes::JOBS_LIST, &json!({})).await;
    assert!(ready, "the registry agent reaches status Ready; jobs: {jobs}");

    let (status, session) = h.post(routes::CREATE_SESSION, &json!({ "agent_id": REGISTRY_ID })).await;
    assert_eq!(status, 200, "a session starts on the registry agent: {session}");
    let session_id = session["id"].clone();
    for _ in 0..200 {
        let (_, transcript) = h.post(routes::GET_TRANSCRIPT, &json!({ "session_id": session_id })).await;
        if transcript["session"]["state"] == "idle" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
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
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(text.contains("fixture reply"), "the reply is in the transcript: {text}");
    let _ = h.dir.path();
}
