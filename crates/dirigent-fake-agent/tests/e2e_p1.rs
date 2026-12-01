//! CV-28: the P1 conversation end to end. The real server, the real ACP driver and the scripted fake agent are driven
//! over HTTP and WebSocket through steps 1 to 10 of the P1 exit flow. Nothing calls a model or the network; the
//! listener binds to loopback only. Step 11 (`just bench`) is recorded in the commit message, not here.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, missing_docs)]

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use dirigent_protocol::{ATTACHMENT_FILENAME_HEADER, CSRF_HEADER, routes};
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
const TOKEN: &str = "e2e-p1-test-token-16+";
/// Every wait of the flow gives up after this long (the spec's 30 s limit).
const WAIT: Duration = Duration::from_secs(30);
/// The fake agent's scenario, the file the broken-driver check reads too.
const SCENARIO: &str = include_str!("../scenarios/e2e_p1.json");
/// A 1x1 PNG, written by hand.
const PNG_HEX: &str = "89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4890000000d49444154789c6360f8cfc0f01f0005000201a37d80370000000049454e44ae426082";
/// A text-only agent: no image support, so a prompt with an image gets 422 `unsupported`.
const PLAIN_SCENARIO: &str = r#"{ "chunk_delay_ms": 0, "prompts": [ { "steps": [ { "message": "plain {blocks}" }, { "end": "end_turn" } ] } ] }"#;

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// The bytes of [`PNG_HEX`].
fn png() -> Vec<u8> {
    (0..PNG_HEX.len()).step_by(2).map(|i| u8::from_str_radix(&PNG_HEX[i..i + 2], 16).expect("hex")).collect()
}

/// The paths the test needs from the scenario directory.
struct Fixtures {
    scenario: PathBuf,
    plain: PathBuf,
}

/// Writes the fixtures; the scenario is the checked-in `e2e_p1.json`.
fn fixtures(root: &Path) -> Fixtures {
    let scenario = root.join("e2e_p1.json");
    std::fs::write(&scenario, SCENARIO).expect("scenario file");
    let plain = root.join("plain.json");
    std::fs::write(&plain, PLAIN_SCENARIO).expect("plain scenario file");
    Fixtures { scenario, plain }
}

/// Starts the real app on loopback with `demo` (image + resume) and `plain` (text only) agents, on `root/data`.
async fn start_server(root: &Path, fx: &Fixtures) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let data_dir = root.join("data");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    let mut config = ServerConfig::new(data_dir);
    config.listen = SocketAddr::from(([127, 0, 0, 1], 0));
    config.access_token = Some(TOKEN.to_owned());
    let store = Store::open(&config.database_path()).expect("store");
    ensure_access_token(&store, &config).expect("token");
    let spec = |id: &str, name: &str, script: &Path| AgentSpec {
        id: id.to_owned(),
        name: name.to_owned(),
        command: env!("CARGO_BIN_EXE_dirigent-fake-agent").to_owned(),
        args: vec!["--script".to_owned(), script.display().to_string()],
        env: Vec::new(),
        description: None,
    };
    let specs = [spec("demo", "Demo agent", &fx.scenario), spec("plain", "Plain agent", &fx.plain)];
    let drivers = build_drivers(&specs, None);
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

    /// POST raw bytes with extra headers (attachment upload); returns the status and the parsed body.
    async fn post_bytes(&self, path: &str, headers: &[(&str, &str)], body: Vec<u8>) -> (u16, Value) {
        let mut req = self.http.post(format!("{}{path}", self.base)).header(CSRF_HEADER, &self.csrf);
        for (name, value) in headers {
            req = req.header(*name, *value);
        }
        let resp = req.body(body).send().await.expect("upload");
        let status = resp.status().as_u16();
        (status, resp.json::<Value>().await.unwrap_or(Value::Null))
    }

    /// GET; returns the status and the raw bytes.
    async fn get_bytes(&self, path: &str) -> (u16, Vec<u8>) {
        let resp = self.http.get(format!("{}{path}", self.base)).send().await.expect("get");
        let status = resp.status().as_u16();
        (status, resp.bytes().await.map_or_else(|_| Vec::new(), |b| b.to_vec()))
    }
}

/// Opens the event stream with the session cookie and reads its hello frame.
async fn open_events(addr: SocketAddr, cookie: &str) -> Ws {
    let mut request = format!("ws://{addr}{}", routes::EVENTS).into_client_request().expect("ws request");
    request.headers_mut().insert("cookie", cookie.parse().expect("cookie header"));
    let (mut ws, _) = tokio_tungstenite::connect_async(request).await.expect("websocket connects");
    assert_eq!(next_json(&mut ws).await["type"], "hello");
    ws
}

/// The next JSON frame; fails when the stream ends.
async fn next_json(ws: &mut Ws) -> Value {
    loop {
        match tokio::time::timeout(WAIT, ws.next()).await.expect("no frame within 30 s") {
            Some(Ok(Message::Text(text))) => return serde_json::from_str(text.as_str()).expect("json frame"),
            Some(Ok(_)) => {}
            other => panic!("event stream ended: {other:?}"),
        }
    }
}

/// Reads frames until a global event of `kind` arrives (30 s limit).
async fn wait_global(ws: &mut Ws, kind: &str, pred: impl Fn(&Value) -> bool) -> Value {
    loop {
        let msg = next_json(ws).await;
        if msg["type"] == "global" && msg["event"]["type"] == kind && pred(&msg["event"]["data"]) {
            return msg;
        }
    }
}

/// Sends a prompt with attachments; asserts it is accepted.
async fn send_prompt(client: &Client, session_id: &str, text: &str, attachments: &[String]) {
    let (status, body) = client
        .post(routes::PROMPT, &json!({ "session_id": session_id, "text": text, "attachments": attachments }))
        .await;
    assert_eq!(status, 200, "prompt accepted: {body}");
}

/// The transcript items of one `type`.
fn items_of<'a>(items: &'a [Value], kind: &str) -> Vec<&'a Value> {
    items.iter().filter(|item| item["type"] == kind).collect()
}

/// The transcript with its detail (usage, commands, queue).
async fn transcript(client: &Client, sid: &str) -> Value {
    let (status, body) = client.post(routes::GET_TRANSCRIPT, &json!({ "session_id": sid })).await;
    assert_eq!(status, 200, "transcript: {body}");
    body
}

/// Polls the transcript until `done` holds; gives up after 30 s.
async fn transcript_until(client: &Client, sid: &str, done: impl Fn(&Value) -> bool) -> Value {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let body = transcript(client, sid).await;
        if done(&body) {
            return body;
        }
        assert!(tokio::time::Instant::now() < deadline, "condition not met within 30 s: {body}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Polls a script run until it has ended; returns the run and its output text (30 s limit).
async fn script_done(client: &Client, run_id: &str) -> (Value, String) {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let (_, out) = client.post(routes::SCRIPT_OUTPUT, &json!({ "run_id": run_id, "since": 0 })).await;
        if out["run"]["status"] != "running" {
            return (out["run"].clone(), out["text"].as_str().unwrap_or_default().to_owned());
        }
        assert!(tokio::time::Instant::now() < deadline, "script still running after 30 s");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Creates a session of `agent` (in `project` when given) and waits until it is idle.
async fn create(client: &Client, ws: &mut Ws, agent: &str, project: Option<&str>) -> String {
    let mut body = json!({ "agent_id": agent });
    if let Some(project) = project {
        body["project_id"] = json!(project);
    }
    let (status, created) = client.post(routes::CREATE_SESSION, &body).await;
    assert_eq!(status, 200, "create: {created}");
    let sid = created["id"].as_str().expect("session id").to_owned();
    wait_session(ws, &sid, "state_changed", |d| d["state"] == "idle").await;
    sid
}

/// Reads frames until an event of `kind` for session `sid` whose data satisfies `pred` arrives (30 s limit).
async fn wait_session(ws: &mut Ws, sid: &str, kind: &str, pred: impl Fn(&Value) -> bool) -> Value {
    loop {
        let msg = next_json(ws).await;
        if msg["type"] == "event"
            && msg["event"]["session_id"] == sid
            && msg["event"]["kind"]["type"] == kind
            && pred(&msg["event"]["kind"]["data"])
        {
            return msg;
        }
    }
}

/// Sends a prompt and waits for its turn of `sid` to end and the session to go idle again.
async fn prompt_and_settle(client: &Client, ws: &mut Ws, sid: &str, text: &str, attachments: &[String]) {
    send_prompt(client, sid, text, attachments).await;
    wait_session(ws, sid, "turn_ended", |d| d["stop_reason"] == "end_turn").await;
    wait_session(ws, sid, "state_changed", |d| d["state"] == "idle").await;
}

/// Step 1: a project in a temp folder, a saved run script, run to exit code 0 with its output.
async fn step1_project(client: &Client, folder: &Path) -> String {
    let (status, project) =
        client.post(routes::PROJECT_ADD, &json!({ "path": folder.display().to_string() })).await;
    assert_eq!(status, 200, "add project: {project}");
    let pid = project["id"].as_str().expect("project id").to_owned();
    let (status, saved) = client
        .post(
            routes::SCRIPT_SAVE,
            &json!({ "project_id": pid, "kind": "run", "name": "hello", "command": "echo e2e-hello" }),
        )
        .await;
    assert_eq!(status, 200, "save script: {saved}");
    let script = saved["scripts"]
        .as_array()
        .expect("scripts")
        .iter()
        .find(|s| s["name"] == "hello")
        .expect("saved script")["id"]
        .as_str()
        .expect("script id")
        .to_owned();
    let (status, run) =
        client.post(routes::SCRIPT_RUN, &json!({ "project_id": pid, "script_id": script })).await;
    assert_eq!(status, 200, "run: {run}");
    let (run, text) = script_done(client, run["id"].as_str().expect("run id")).await;
    assert_eq!(run["status"], "succeeded");
    assert_eq!(run["exit_code"], 0);
    assert!(text.contains("e2e-hello"), "output shows: {text}");
    pid
}

/// Step 2: a PNG and a text file attached to a prompt; the transcript, the echo and the image download agree.
async fn step2_attachments(client: &Client, ws: &mut Ws, sid: &str) -> (String, String) {
    let (status, meta) =
        client.post_bytes(routes::ATTACHMENT_UPLOAD, &[(ATTACHMENT_FILENAME_HEADER, "dot.png")], png()).await;
    assert_eq!(status, 200, "png upload: {meta}");
    let png_id = meta["id"].as_str().expect("png id").to_owned();
    let (status, text) = client
        .post_bytes(
            routes::ATTACHMENT_UPLOAD,
            &[(ATTACHMENT_FILENAME_HEADER, "notes.txt")],
            b"hello notes".to_vec(),
        )
        .await;
    assert_eq!(status, 200, "text upload: {text}");
    let text_id = text["id"].as_str().expect("text id").to_owned();

    prompt_and_settle(client, ws, sid, "look at these", &[png_id.clone(), text_id.clone()]).await;
    let body = transcript(client, sid).await;
    let items = body["items"].as_array().expect("items");
    let sent = items_of(items, "user_message");
    assert_eq!(sent.last().expect("user message")["attachments"].as_array().expect("attachments").len(), 2);
    let echo: String = items_of(items, "agent_message").iter().filter_map(|i| i["text"].as_str()).collect();
    assert!(echo.contains("image:image/png"), "echo shows the image block: {echo}");
    assert!(echo.contains("resource:text/plain"), "echo shows the resource block: {echo}");

    let (status, bytes) = client.get_bytes(&routes::ATTACHMENT_GET.replace("{id}", &png_id)).await;
    assert_eq!(status, 200);
    assert_eq!(bytes, png(), "the image downloads byte for byte");
    (png_id, text_id)
}

/// Step 3: the same image prompt on an agent without image support answers 422 `unsupported`.
async fn step3_unsupported(client: &Client, ws: &mut Ws, pid: &str, png_id: &str) -> String {
    let plain = create(client, ws, "plain", Some(pid)).await;
    let (status, body) = client
        .post(routes::PROMPT, &json!({ "session_id": plain, "text": "look", "attachments": [png_id] }))
        .await;
    assert_eq!(status, 422, "refused: {body}");
    assert_eq!(body["code"], "unsupported");
    plain
}

/// Step 4: usage shows in the detail; `compact` is listed, produces a compaction item and lowers the usage.
async fn step4_usage_compact(client: &Client, ws: &mut Ws, sid: &str) {
    prompt_and_settle(client, ws, sid, "usage check", &[]).await;
    let before = transcript(client, sid).await;
    assert_eq!(before["detail"]["usage"]["used"], 9000, "usage in the detail: {before}");
    let commands = before["detail"]["commands"].as_array().expect("commands");
    assert!(commands.iter().any(|c| c["name"] == "compact"), "compact is listed: {commands:?}");

    let (status, body) = client.post(routes::COMPACT_SESSION, &json!({ "session_id": sid })).await;
    assert_eq!(status, 200, "compact: {body}");
    wait_session(ws, sid, "state_changed", |d| d["state"] == "idle").await;
    let after = transcript_until(client, sid, |b| {
        b["detail"]["usage"]["used"] == 1200
            && !items_of(b["items"].as_array().expect("items"), "compaction").is_empty()
    })
    .await;
    assert!(after["detail"]["usage"]["used"].as_u64() < before["detail"]["usage"]["used"].as_u64());
}

/// The active sessions, as the list route answers them.
async fn list_sessions(client: &Client) -> Vec<Value> {
    list_with(client, false).await
}

/// The archived sessions, as the list route answers them.
async fn list_archived(client: &Client) -> Vec<Value> {
    list_with(client, true).await
}

/// The sessions of one list: archived or active.
async fn list_with(client: &Client, archived: bool) -> Vec<Value> {
    let (status, body) = client.post(routes::LIST_SESSIONS, &json!({ "archived": archived })).await;
    assert_eq!(status, 200, "list: {body}");
    body["sessions"].as_array().expect("sessions").clone()
}

/// The session with `sid` in `list`.
fn find<'a>(list: &'a [Value], sid: &str) -> &'a Value {
    list.iter().find(|s| s["id"] == sid).expect("session listed")
}

/// Step 5: two messages queued during a slow turn run in order; a cancel pauses the queue; resume sends the rest.
/// Ends with one more item queued behind a cancel, so the queue stays paused for the restart check of step 9.
async fn step5_queue(client: &Client, ws: &mut Ws, sid: &str) {
    send_prompt(client, sid, "slow one", &[]).await;
    wait_session(ws, sid, "state_changed", |d| d["state"] == "running").await;
    for text in ["q1", "q2"] {
        let (status, body) =
            client.post(routes::QUEUE_ADD, &json!({ "session_id": sid, "text": text })).await;
        assert_eq!(status, 200, "queue {text}: {body}");
    }
    let body = transcript_until(client, sid, |b| {
        user_texts(b).ends_with(&["slow one".to_owned(), "q1".to_owned(), "q2".to_owned()])
            && b["detail"]["queue"]["items"].as_array().is_some_and(Vec::is_empty)
            && b["session"]["state"]["state"] == "idle"
    })
    .await;
    assert!(user_texts(&body).ends_with(&["slow one".to_owned(), "q1".to_owned(), "q2".to_owned()]));

    send_prompt(client, sid, "slow two", &[]).await;
    wait_session(ws, sid, "state_changed", |d| d["state"] == "running").await;
    let (status, body) = client.post(routes::QUEUE_ADD, &json!({ "session_id": sid, "text": "q3" })).await;
    assert_eq!(status, 200, "queue q3: {body}");
    let (status, _) = client.post(routes::CANCEL, &json!({ "session_id": sid })).await;
    assert_eq!(status, 200);
    transcript_until(client, sid, |b| b["detail"]["queue"]["paused"] == true).await;
    let (status, _) = client.post(routes::QUEUE_RESUME, &json!({ "session_id": sid })).await;
    assert_eq!(status, 200);
    transcript_until(client, sid, |b| {
        items_of(b["items"].as_array().expect("items"), "user_message").iter().any(|i| i["text"] == "q3")
            && b["detail"]["queue"]["items"].as_array().is_some_and(Vec::is_empty)
            && b["session"]["state"]["state"] == "idle"
    })
    .await;

    send_prompt(client, sid, "slow three", &[]).await;
    wait_session(ws, sid, "state_changed", |d| d["state"] == "running").await;
    let (status, body) = client.post(routes::QUEUE_ADD, &json!({ "session_id": sid, "text": "q4" })).await;
    assert_eq!(status, 200, "queue q4: {body}");
    let (status, _) = client.post(routes::CANCEL, &json!({ "session_id": sid })).await;
    assert_eq!(status, 200);
    transcript_until(client, sid, |b| {
        b["detail"]["queue"]["paused"] == true
            && b["detail"]["queue"]["items"].as_array().is_some_and(|i| i.len() == 1)
    })
    .await;
}

/// Step 6: a fork after the first reply starts a new session whose first prompt carries the context block.
async fn step6_fork(client: &Client, ws: &mut Ws, sid: &str) -> String {
    let body = transcript(client, sid).await;
    let reply = items_of(body["items"].as_array().expect("items"), "agent_message")[0]["id"].clone();
    let (status, forked) = client
        .post(
            routes::FORK_SESSION,
            &json!({ "session_id": sid, "anchor": { "kind": "after_reply", "message_id": reply } }),
        )
        .await;
    assert_eq!(status, 200, "fork: {forked}");
    let fork = forked["session"]["id"].as_str().expect("fork id").to_owned();
    wait_session(ws, &fork, "state_changed", |d| d["state"] == "idle").await;
    prompt_and_settle(client, ws, &fork, "echo fork", &[]).await;
    let body = transcript(client, &fork).await;
    let echo: String = items_of(body["items"].as_array().expect("items"), "agent_message")
        .iter()
        .filter_map(|i| i["text"].as_str())
        .collect();
    assert!(echo.contains("blocks=text,text"), "the fork's first prompt carries the context block: {echo}");
    fork
}

/// Step 7: rename, archive and restore; the activity mark of the finished turn shows, then clears.
async fn step7_session_ops(client: &Client, ws: &mut Ws, sid: &str, fork: &str) -> String {
    let (status, _) =
        client.post(routes::RENAME_SESSION, &json!({ "session_id": sid, "title": "Renamed" })).await;
    assert_eq!(status, 200);
    let extra = create(client, ws, "demo", None).await;
    let (status, _) = client.post(routes::ARCHIVE_SESSION, &json!({ "session_id": fork })).await;
    assert_eq!(status, 200);
    assert!(find(&list_archived(client).await, fork)["archived_at_ms"].is_i64(), "fork is archived");
    let (status, _) = client.post(routes::RESTORE_SESSION, &json!({ "session_id": fork })).await;
    assert_eq!(status, 200);
    assert!(find(&list_sessions(client).await, fork)["archived_at_ms"].is_null(), "fork is restored");

    let (status, _) = client.post(routes::ARCHIVE_SESSION, &json!({ "session_id": extra })).await;
    assert_eq!(status, 200);
    assert!(find(&list_archived(client).await, &extra)["archived_at_ms"].is_i64(), "extra is archived");
    let list = list_sessions(client).await;
    assert_eq!(find(&list, sid)["title"], "Renamed");
    assert!(
        find(&list, fork)["activity"]["unhandled"] == true,
        "the finished turn is marked: {}",
        find(&list, fork)
    );
    let (status, _) = client.post(routes::ACTIVITY_CLEAR, &json!({ "session_ids": [fork] })).await;
    assert_eq!(status, 200);
    let list = list_sessions(client).await;
    assert!(find(&list, fork)["activity"]["unhandled"] != true, "the mark is cleared");
    extra
}

/// Step 8: a settings change reaches every open browser as `SettingsChanged`.
async fn step8_settings(client: &Client, ws: &mut Ws, other: &mut Ws) {
    let patch = json!({ "patch": { "conversation": { "queue_pause_after_cancel": false } } });
    let (status, body) = client.post(routes::SETTINGS_UPDATE, &patch).await;
    assert_eq!(status, 200, "settings: {body}");
    for browser in [ws, other] {
        let msg = wait_global(browser, "settings_changed", |d| {
            d["conversation"]["queue_pause_after_cancel"] == false
        })
        .await;
        assert_eq!(msg["event"]["data"]["conversation"]["queue_pause_after_cancel"], false);
    }
}

/// The user message texts of a transcript, in order.
fn user_texts(body: &Value) -> Vec<String> {
    items_of(body["items"].as_array().expect("items"), "user_message")
        .iter()
        .filter_map(|i| i["text"].as_str().map(str::to_owned))
        .collect()
}

/// The paths of all files below `dir`, for assertion messages.
fn list_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .flat_map(|e| if e.path().is_dir() { list_files(&e.path()) } else { vec![e.path()] })
        .collect()
}

/// Number of files below `dir` (the attachment store), 0 when it does not exist.
fn count_files(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries.filter_map(Result::ok).map(|e| if e.path().is_dir() { count_files(&e.path()) } else { 1 }).sum()
}

/// Stops the running server and starts a new one on the same data directory.
async fn restart(
    root: &Path,
    fx: &Fixtures,
    serve: &tokio::task::JoinHandle<()>,
) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    serve.abort();
    start_server(root, fx).await
}

/// Step 9: after a restart on the same data directory, sessions, archive flags, project, settings, usage and the
/// paused queue are intact; a prompt to the closed session resumes it with the agent's `resume:<id>` echo.
async fn step9_restart(
    root: &Path,
    fx: &Fixtures,
    serve: &tokio::task::JoinHandle<()>,
    ids: &Ids,
) -> (Client, Ws, tokio::task::JoinHandle<()>) {
    let (addr, serve) = restart(root, fx, serve).await;
    let (client, boot) = Client::pair(addr).await;
    assert!(boot["projects"].as_array().expect("projects").iter().any(|p| p["id"] == ids.project));

    let list = list_sessions(&client).await;
    assert!(
        find(&list_archived(&client).await, &ids.extra)["archived_at_ms"].is_i64(),
        "the archived session stays archived"
    );
    assert!(find(&list, &ids.fork)["archived_at_ms"].is_null(), "the restored fork stays active");
    assert_eq!(find(&list, &ids.sid)["title"], "Renamed");

    let (_, settings) = client.post(routes::SETTINGS_GET, &json!({})).await;
    assert_eq!(settings["conversation"]["queue_pause_after_cancel"], false, "the settings change survives");

    let body = transcript(&client, &ids.sid).await;
    assert_eq!(body["detail"]["usage"]["used"], 1200, "usage survives the restart");
    assert_eq!(body["detail"]["queue"]["paused"], true, "the queue is still paused");
    assert_eq!(
        body["detail"]["queue"]["items"].as_array().expect("queue").len(),
        1,
        "the queued item survives"
    );

    // Lazy resume: the closed session takes its next prompt through session/resume, and the agent echoes it.
    let mut ws = open_events(addr, &client.cookie).await;
    prompt_and_settle(&client, &mut ws, &ids.sid, "after restart", &[]).await;
    let body = transcript(&client, &ids.sid).await;
    let echo: String = items_of(body["items"].as_array().expect("items"), "agent_message")
        .iter()
        .filter_map(|i| i["text"].as_str())
        .collect();
    // The fake agent names its own session `sess-1` and echoes `resume:<agent id>` for a resumed start.
    assert!(echo.contains("resumed=resume:sess-1"), "the agent resumed the session: {echo}");
    (client, ws, serve)
}

/// Step 10: deleting a session removes its attachment files only when no other session still holds them. The fork
/// holds both attachments, so deleting the source keeps them; deleting the fork last removes them, and a restart
/// shows nothing left.
async fn step10_delete(
    root: &Path,
    fx: &Fixtures,
    serve: &tokio::task::JoinHandle<()>,
    client: &Client,
    ws: &mut Ws,
    ids: &Ids,
) {
    let attachments = root.join("data").join("attachments");
    assert_eq!(
        count_files(&attachments),
        2,
        "the PNG and the text file are on disk: {:?}",
        list_files(&attachments)
    );

    let (status, body) = client.post(routes::DELETE_SESSION, &json!({ "session_id": ids.sid })).await;
    assert_eq!(status, 200, "delete source: {body}");
    wait_session(ws, &ids.sid, "deleted", |_| true).await;
    assert_eq!(count_files(&attachments), 2, "the fork still holds both files");
    let (status, _) = client.get_bytes(&routes::ATTACHMENT_GET.replace("{id}", &ids.png)).await;
    assert_eq!(status, 200, "the fork's image still downloads");

    let (status, body) = client.post(routes::DELETE_SESSION, &json!({ "session_id": ids.fork })).await;
    assert_eq!(status, 200, "delete fork: {body}");
    wait_session(ws, &ids.fork, "deleted", |_| true).await;
    assert_eq!(
        count_files(&attachments),
        0,
        "the last holder removed both files: {:?}",
        list_files(&attachments)
    );

    let (addr, serve) = restart(root, fx, serve).await;
    let (client, _) = Client::pair(addr).await;
    let list = list_sessions(&client).await;
    assert!(
        list.iter().all(|s| s["id"] != ids.sid && s["id"] != ids.fork),
        "both deleted sessions are gone after a restart"
    );
    let (status, _) = client.post(routes::GET_TRANSCRIPT, &json!({ "session_id": ids.sid })).await;
    assert_eq!(status, 404, "the source transcript is gone");
    for id in [&ids.png, &ids.text] {
        let (status, _) = client.get_bytes(&routes::ATTACHMENT_GET.replace("{id}", id)).await;
        assert_eq!(status, 404, "attachment {id} is gone");
    }
    assert_eq!(count_files(&attachments), 0, "no attachment files remain after a restart");
    serve.abort();
}

/// Ids the flow carries from step to step.
struct Ids {
    project: String,
    sid: String,
    fork: String,
    extra: String,
    png: String,
    text: String,
}

#[tokio::test]
async fn conversation_end_to_end_over_http_and_websocket() {
    tokio::time::timeout(Duration::from_secs(300), flow()).await.expect("end-to-end flow exceeded 300 s");
}

async fn flow() {
    let dir = tempfile::tempdir().expect("tempdir");
    let folder = dir.path().join("project");
    std::fs::create_dir_all(&folder).expect("project folder");
    let fx = fixtures(dir.path());
    let (addr, serve) = start_server(dir.path(), &fx).await;

    let (client, _) = Client::pair(addr).await;
    let mut ws = open_events(addr, &client.cookie).await;
    let mut other = open_events(addr, &client.cookie).await;

    // Step 1
    let project = step1_project(&client, &folder).await;
    // Step 2
    let sid = create(&client, &mut ws, "demo", Some(&project)).await;
    let (png_id, text_id) = step2_attachments(&client, &mut ws, &sid).await;
    // Step 3
    step3_unsupported(&client, &mut ws, &project, &png_id).await;
    // Step 4
    step4_usage_compact(&client, &mut ws, &sid).await;
    // Step 5
    step5_queue(&client, &mut ws, &sid).await;
    // Step 6
    let fork = step6_fork(&client, &mut ws, &sid).await;
    // Step 7
    let extra = step7_session_ops(&client, &mut ws, &sid, &fork).await;
    // Step 8
    step8_settings(&client, &mut ws, &mut other).await;

    let ids = Ids { project, sid, fork, extra, png: png_id, text: text_id };
    // Step 9
    let (client, mut ws, serve) = step9_restart(dir.path(), &fx, &serve, &ids).await;
    // Step 10
    step10_delete(dir.path(), &fx, &serve, &client, &mut ws, &ids).await;
}

/// The user documents the index must link, each written by CV-19 to CV-24 and CV-27.
const USER_DOCS: [&str; 7] = [
    "queue-and-steer.md",
    "attachments.md",
    "context-and-activity.md",
    "sessions.md",
    "projects.md",
    "settings.md",
    "fork.md",
];

/// The user docs index links every user document and every linked file exists.
#[test]
fn user_docs_index_lists_every_document() {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/user");
    let index = std::fs::read_to_string(docs.join("README.md")).expect("docs/user/README.md");
    for doc in USER_DOCS {
        assert!(index.contains(&format!("]({doc})")), "the index links {doc}");
        assert!(docs.join(doc).is_file(), "{doc} exists");
    }
}
