//! End-to-end test of the P0 exit flow: the real server, the real ACP driver and the scripted fake agent, driven over
//! HTTP and WebSocket. Nothing calls a model or the network; the listener binds to loopback only.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, missing_docs)]

use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_server::agents_config::{AgentSpec, build_drivers};
use dirigent_server::app::{AppState, build_app};
use dirigent_server::config::ServerConfig;
use dirigent_server::startup::ensure_access_token;
use dirigent_store::Store;
use futures::StreamExt;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

/// Access token of the test server. Not a secret: the server runs on loopback for this test only.
const TOKEN: &str = "e2e-test-token-16+";
/// Upper bound of the whole flow, as required for every test.
const LIMIT: Duration = Duration::from_secs(15);

/// Scripted turns. "stream" streams a tool card and text; "permit" asks for permission; "slow" sleeps until cancelled.
const SCENARIO: &str = r#"{
  "chunk_delay_ms": 1,
  "prompts": [
    { "match": "stream", "steps": [
        { "tool_call": { "id": "c1", "title": "Read notes", "kind": "read", "status": "pending" } },
        { "tool_update": { "id": "c1", "status": "completed", "text": "done" } },
        { "message": "streamed answer" },
        { "end": "end_turn" } ] },
    { "match": "permit", "steps": [
        { "tool_call": { "id": "c2", "title": "Run rm", "kind": "execute", "status": "pending" } },
        { "permission": { "tool_call_id": "c2", "title": "Run rm?",
            "options": [
              { "id": "allow", "name": "Allow", "kind": "allow_once" },
              { "id": "reject", "name": "Reject", "kind": "reject_once" } ],
            "on_reject": "end_turn" } },
        { "message": "continued" },
        { "end": "end_turn" } ] },
    { "match": "slow", "steps": [ { "sleep_ms": 5000 }, { "message": "never" } ] }
  ]
}"#;

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Starts the real app on loopback with one ACP agent, `demo`, that runs the fake agent with `scenario`.
async fn start_server(root: &Path, scenario: &Path) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let data_dir = root.join("data");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    let mut config = ServerConfig::new(data_dir);
    config.listen = SocketAddr::from(([127, 0, 0, 1], 0));
    config.access_token = Some(TOKEN.to_owned());
    let store = Store::open(&config.database_path()).expect("store");
    ensure_access_token(&store, &config).expect("token");
    let spec = AgentSpec {
        id: "demo".to_owned(),
        name: "Demo agent".to_owned(),
        command: env!("CARGO_BIN_EXE_dirigent-fake-agent").to_owned(),
        args: vec!["--script".to_owned(), scenario.display().to_string()],
        env: Vec::new(),
        description: None,
    };
    let drivers = build_drivers(&[spec], None);
    let app = build_app(AppState::new(config, store, drivers));
    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let serve = tokio::spawn(async move {
        let _ = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await;
    });
    (addr, serve)
}

/// A paired HTTP client with its CSRF token and session cookie.
struct Client {
    http: reqwest::Client,
    base: String,
    csrf: String,
    cookie: String,
}

impl Client {
    /// Pairs with the token and bootstraps; returns the client and the bootstrap body.
    async fn pair(addr: SocketAddr) -> (Self, Value) {
        let http = reqwest::Client::builder().cookie_store(true).build().expect("client");
        let base = format!("http://{addr}");
        let resp = http
            .post(format!("{base}{}", routes::PAIR))
            .json(&json!({ "token": TOKEN }))
            .send()
            .await
            .expect("pair request");
        assert_eq!(resp.status(), 200, "pairing with the right token succeeds");
        let cookie = resp
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|v| {
                v.split(';').next().filter(|p| p.starts_with("dirigent_session=")).map(str::to_owned)
            })
            .expect("session cookie");
        let mut client = Self { http, base, csrf: String::new(), cookie };
        let (status, boot) = client.post(routes::BOOTSTRAP, &json!({})).await;
        assert_eq!(status, 200);
        boot["csrf_token"].as_str().expect("csrf token").clone_into(&mut client.csrf);
        (client, boot)
    }

    /// POST with the CSRF header and a JSON body; returns the status and the parsed body.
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
}

async fn open_events(addr: SocketAddr, cookie: &str) -> Ws {
    let mut request = format!("ws://{addr}{}", routes::EVENTS).into_client_request().expect("ws request");
    request.headers_mut().insert("cookie", cookie.parse().expect("cookie header"));
    let (mut ws, _) = tokio_tungstenite::connect_async(request).await.expect("websocket connects");
    assert_eq!(next_json(&mut ws).await["type"], "hello");
    ws
}

async fn next_json(ws: &mut Ws) -> Value {
    loop {
        match ws.next().await {
            Some(Ok(Message::Text(text))) => return serde_json::from_str(text.as_str()).expect("json frame"),
            Some(Ok(_)) => {}
            other => panic!("event stream ended: {other:?}"),
        }
    }
}

/// Reads frames until an event of `kind` whose data satisfies `pred` arrives.
async fn wait_for(ws: &mut Ws, kind: &str, pred: impl Fn(&Value) -> bool) -> Value {
    loop {
        let msg = next_json(ws).await;
        if msg["type"] == "event"
            && msg["event"]["kind"]["type"] == kind
            && pred(&msg["event"]["kind"]["data"])
        {
            return msg;
        }
    }
}

async fn send_prompt(client: &Client, session_id: &str, text: &str) {
    let (status, body) =
        client.post(routes::PROMPT, &json!({ "session_id": session_id, "text": text })).await;
    assert_eq!(status, 200, "prompt accepted: {body}");
}

/// The transcript items of one `type`.
fn items_of<'a>(items: &'a [Value], kind: &str) -> Vec<&'a Value> {
    items.iter().filter(|item| item["type"] == kind).collect()
}

#[tokio::test]
async fn p0_exit_flow_over_http_and_websocket() {
    tokio::time::timeout(LIMIT, flow()).await.expect("end-to-end flow exceeded 15 s");
}

async fn flow() {
    let dir = tempfile::tempdir().expect("tempdir");
    let scenario = dir.path().join("scenario.json");
    std::fs::write(&scenario, SCENARIO).expect("scenario file");
    let (addr, serve) = start_server(dir.path(), &scenario).await;

    let health = reqwest::get(format!("http://{addr}{}", routes::HEALTH)).await.expect("healthz");
    assert_eq!(health.status(), 200);

    // Pair and bootstrap: the demo agent is listed and available.
    let (client, boot) = Client::pair(addr).await;
    let demo =
        boot["agents"].as_array().expect("agents").iter().find(|a| a["id"] == "demo").expect("demo listed");
    assert_eq!(demo["available"], true);

    let mut ws = open_events(addr, &client.cookie).await;
    let (status, created) = client.post(routes::CREATE_SESSION, &json!({ "agent_id": "demo" })).await;
    assert_eq!(status, 200);
    let sid = created["id"].as_str().expect("session id").to_owned();
    wait_for(&mut ws, "state_changed", |d| d["state"] == "idle").await;

    // Turn 1: streamed text and a tool card.
    send_prompt(&client, &sid, "please stream").await;
    wait_for(&mut ws, "item_added", |d| d["type"] == "tool_call").await;
    wait_for(&mut ws, "agent_message_chunk", |_| true).await;
    wait_for(&mut ws, "turn_ended", |d| d["stop_reason"] == "end_turn").await;
    wait_for(&mut ws, "state_changed", |d| d["state"] == "idle").await;

    // Turn 2: a permission prompt, answered with "allow".
    send_prompt(&client, &sid, "please permit").await;
    let request = wait_for(&mut ws, "item_added", |d| d["type"] == "permission_request").await;
    let request_id = request["event"]["kind"]["data"]["id"].as_str().expect("request id").to_owned();
    let (status, _) = client
        .post(
            routes::ANSWER_PERMISSION,
            &json!({ "session_id": sid, "request_id": request_id, "option_id": "allow" }),
        )
        .await;
    assert_eq!(status, 200);
    wait_for(&mut ws, "permission_resolved", |d| d["resolution"]["option_id"] == "allow").await;
    wait_for(&mut ws, "turn_ended", |d| d["stop_reason"] == "end_turn").await;
    wait_for(&mut ws, "state_changed", |d| d["state"] == "idle").await;

    // Turn 3: a slow turn, cancelled while it runs.
    send_prompt(&client, &sid, "please go slow").await;
    wait_for(&mut ws, "state_changed", |d| d["state"] == "running").await;
    let (status, _) = client.post(routes::CANCEL, &json!({ "session_id": sid })).await;
    assert_eq!(status, 200);
    wait_for(&mut ws, "turn_ended", |d| d["stop_reason"] == "cancelled").await;
    wait_for(&mut ws, "state_changed", |d| d["state"] == "idle").await;

    // Read the transcript back over HTTP.
    let (status, transcript) = client.post(routes::GET_TRANSCRIPT, &json!({ "session_id": sid })).await;
    assert_eq!(status, 200);
    let items = transcript["items"].as_array().expect("items");
    let users: Vec<&str> =
        items_of(items, "user_message").iter().filter_map(|i| i["text"].as_str()).collect();
    assert_eq!(users, ["please stream", "please permit", "please go slow"]);
    let replies: String =
        items_of(items, "agent_message").iter().filter_map(|i| i["text"].as_str()).collect();
    assert!(replies.contains("streamed answer"), "streamed text is in the transcript: {replies}");
    assert!(!items_of(items, "tool_call").is_empty(), "the tool card is in the transcript");
    let permissions = items_of(items, "permission_request");
    assert_eq!(permissions.len(), 1);
    assert_eq!(permissions[0]["resolution"]["option_id"], "allow");

    drop(ws);
    serve.abort();
}
