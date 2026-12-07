//! TERMW2: a script run's terminal is readable (stream and snapshot) by every paired client and by nobody else, and it
//! is never writable: input, resize, close, extract and the metadata route answer 404. Ordinary terminals keep the
//! owner rule. The run reports its terminal id on the wire.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, missing_docs)]
mod support;

use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_types::ScriptRunId;
use futures::StreamExt;
use serde_json::{Value, json};
use support::{Client, TestServer};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

/// Generous limit: the tests start real process groups.
const LIMIT: Duration = Duration::from_secs(30);

fn term_path(template: &str, id: &str) -> String {
    template.replace("{id}", id)
}

/// A project, a script that prints a marker and sleeps, and its run. Returns the run as the start route answered it.
async fn start_run(client: &Client, root: &std::path::Path, command: &str) -> Value {
    let dir = root.join("proj");
    std::fs::create_dir_all(&dir).expect("folder");
    let (status, project) =
        client.post_json(routes::PROJECT_ADD, &json!({ "path": dir.to_str().expect("utf-8") })).await;
    assert_eq!(status, 200, "add: {project}");
    let project = project["id"].as_str().expect("id").to_owned();
    let (status, saved) = client
        .post_json(
            routes::SCRIPT_SAVE,
            &json!({ "project_id": project, "kind": "run", "name": "marker", "command": command }),
        )
        .await;
    assert_eq!(status, 200, "save: {saved}");
    let script = saved["scripts"][0]["id"].as_str().expect("script id").to_owned();
    let (status, run) =
        client.post_json(routes::SCRIPT_RUN, &json!({ "project_id": project, "script_id": script })).await;
    assert_eq!(status, 200, "run: {run}");
    run
}

/// GET with the client's cookie; the status and the body text.
async fn get(client: &Client, path: &str) -> (u16, String) {
    let resp = client.http.get(format!("{}{path}", client.base)).header("cookie", client.cookie.clone());
    let resp = resp.send().await.expect("request");
    (resp.status().as_u16(), resp.text().await.unwrap_or_default())
}

/// GET without any cookie.
async fn get_bare(client: &Client, path: &str) -> u16 {
    reqwest::Client::new()
        .get(format!("{}{path}", client.base))
        .send()
        .await
        .expect("request")
        .status()
        .as_u16()
}

/// Text of the rows of a snapshot (REST body or stream message data).
fn rows_text(snapshot: &Value) -> String {
    let mut out = String::new();
    for row in snapshot["rows_content"].as_array().into_iter().flatten() {
        for run in row["runs"].as_array().into_iter().flatten() {
            out.push_str(run["text"].as_str().unwrap_or_default());
        }
    }
    out
}

/// Polls the snapshot of a terminal as `client` until its text contains `needle`.
async fn snapshot_with(client: &Client, id: &str, needle: &str) -> Value {
    let deadline = Instant::now() + LIMIT;
    loop {
        let (status, body) = get(client, &term_path(routes::TERM_SNAPSHOT, id)).await;
        if status == 200 {
            let snap: Value = serde_json::from_str(&body).expect("snapshot json");
            if rows_text(&snap).contains(needle) {
                return snap;
            }
        }
        assert!(Instant::now() < deadline, "snapshot never held {needle:?}: {status} {body}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Opens the stream with an optional cookie; the first message, or the HTTP status of a refused upgrade.
async fn first_stream_message(server: &TestServer, id: &str, cookie: Option<&str>) -> Result<Value, u16> {
    let url = format!("ws://{}{}", server.addr, term_path(routes::TERM_STREAM, id));
    let mut request = url.into_client_request().expect("request");
    if let Some(cookie) = cookie {
        request.headers_mut().insert("cookie", cookie.parse().expect("cookie"));
    }
    match tokio_tungstenite::connect_async(request).await {
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => Err(resp.status().as_u16()),
        Err(other) => panic!("unexpected connect error: {other}"),
        Ok((mut ws, _)) => {
            let message = tokio::time::timeout(Duration::from_secs(10), ws.next())
                .await
                .expect("a message in time")
                .expect("a message")
                .expect("frame");
            let Message::Text(body) = message else { panic!("expected text") };
            Ok(serde_json::from_str(body.as_str()).expect("json"))
        }
    }
}

async fn post_input(client: &Client, id: &str) -> u16 {
    let body = json!({ "data_b64": STANDARD.encode(b"echo injected\n") });
    client.post_json(&term_path(routes::TERM_INPUT, id), &body).await.0
}

async fn delete_term(client: &Client, id: &str) -> u16 {
    client
        .http
        .delete(format!("{}{}", client.base, term_path(routes::TERM_CLOSE, id)))
        .header("cookie", client.cookie.clone())
        .header(CSRF_HEADER, client.csrf.clone())
        .send()
        .await
        .expect("request")
        .status()
        .as_u16()
}

/// Test 1: the run reports its terminal id on the start answer, the output answer and the bootstrap list, and it is
/// the terminal the runner holds.
#[tokio::test]
async fn run_reports_its_terminal_id() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let tmp = tempfile::tempdir().expect("tmp");
        let run = start_run(&client, tmp.path(), "echo hello-script; sleep 30").await;
        let id = run["terminal_id"].as_str().expect("terminal_id on the started run").to_owned();
        let (_, term) =
            server.app.scripts.terminal(&ScriptRunId::new(run["id"].as_str().unwrap())).unwrap().unwrap();
        assert_eq!(term.as_str(), id);

        let (_, out) =
            client.post_json(routes::SCRIPT_OUTPUT, &json!({ "run_id": run["id"], "since": 0 })).await;
        assert_eq!(out["run"]["terminal_id"], id.as_str());
        let (_, boot) = client.post_json(routes::BOOTSTRAP, &json!({})).await;
        let listed = boot["runs"].as_array().expect("runs");
        assert!(listed.iter().any(|r| r["terminal_id"] == id.as_str()), "bootstrap: {listed:?}");
        client.post_status(routes::SCRIPT_STOP, &json!({ "run_id": run["id"] })).await;
    })
    .await
    .expect("within the limit");
}

/// Test 2: a second paired client reads the snapshot and the stream of the script terminal; so does the starter.
#[tokio::test]
async fn paired_client_reads_stream_and_snapshot() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let starter = Client::pair(&server).await;
        let other = Client::pair(&server).await;
        let tmp = tempfile::tempdir().expect("tmp");
        let run = start_run(&starter, tmp.path(), "echo hello-script; sleep 30").await;
        let id = run["terminal_id"].as_str().expect("terminal id").to_owned();

        let snap = snapshot_with(&other, &id, "hello-script").await;
        assert!(snap["seq"].as_u64().is_some());
        snapshot_with(&starter, &id, "hello-script").await;

        let first = first_stream_message(&server, &id, Some(&other.cookie)).await.expect("stream opens");
        assert_eq!(first["type"], "snapshot", "{first}");
        assert!(rows_text(&first["data"]).contains("hello-script"), "{first}");
        starter.post_status(routes::SCRIPT_STOP, &json!({ "run_id": run["id"] })).await;
    })
    .await
    .expect("within the limit");
}

/// Test 3: input, resize, close, extract and metadata of a script terminal are refused (404) for every paired client,
/// the starter included, and nothing reaches the process.
#[tokio::test]
async fn script_terminal_is_read_only() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let starter = Client::pair(&server).await;
        let other = Client::pair(&server).await;
        let tmp = tempfile::tempdir().expect("tmp");
        let run = start_run(&starter, tmp.path(), "echo hello-script; sleep 30").await;
        let id = run["terminal_id"].as_str().expect("terminal id").to_owned();
        snapshot_with(&other, &id, "hello-script").await;

        for client in [&other, &starter] {
            assert_eq!(post_input(client, &id).await, 404, "input");
            let (status, _) = client
                .post_json(&term_path(routes::TERM_RESIZE, &id), &json!({ "cols": 100, "rows": 30 }))
                .await;
            assert_eq!(status, 404, "resize");
            assert_eq!(delete_term(client, &id).await, 404, "close");
            let extract = json!({ "from": { "row": 0, "col": 0 }, "to": { "row": 0, "col": 5 } });
            assert_eq!(
                client.post_json(&term_path(routes::TERM_EXTRACT, &id), &extract).await.0,
                404,
                "extract"
            );
            assert_eq!(get(client, &term_path(routes::TERM_GET, &id)).await.0, 404, "info");
            let (_, list) = get(client, routes::TERM_LIST).await;
            assert!(!list.contains(&id), "the list must not show a script terminal: {list}");
        }
        // Nothing was typed or closed: the terminal is still running, the screen has no echo of the input.
        let (session, term) =
            server.app.scripts.terminal(&ScriptRunId::new(run["id"].as_str().unwrap())).unwrap().unwrap();
        let info = server.app.terminals.manager().info(&session, &term).expect("terminal is still held");
        assert_eq!(info.state, dirigent_types::TerminalState::Running);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let (_, body) = get(&other, &term_path(routes::TERM_SNAPSHOT, &id)).await;
        assert!(!body.contains("injected"), "input must not reach the script terminal");
        starter.post_status(routes::SCRIPT_STOP, &json!({ "run_id": run["id"] })).await;
    })
    .await
    .expect("within the limit");
}

/// Test 4: a caller without a session gets 401 on every terminal route, for a script terminal and an ordinary one.
#[tokio::test]
async fn unpaired_caller_gets_401() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let tmp = tempfile::tempdir().expect("tmp");
        let run = start_run(&client, tmp.path(), "echo hello-script; sleep 30").await;
        let id = run["terminal_id"].as_str().expect("terminal id").to_owned();
        let bare = reqwest::Client::new();

        assert_eq!(get_bare(&client, &term_path(routes::TERM_SNAPSHOT, &id)).await, 401, "snapshot");
        assert_eq!(get_bare(&client, &term_path(routes::TERM_GET, &id)).await, 401, "info");
        assert_eq!(first_stream_message(&server, &id, None).await.expect_err("refused"), 401, "stream");
        for (template, body) in [
            (routes::TERM_INPUT, json!({ "data_b64": STANDARD.encode(b"x") })),
            (routes::TERM_RESIZE, json!({ "cols": 80, "rows": 24 })),
        ] {
            let resp = bare
                .post(format!("{}{}", client.base, term_path(template, &id)))
                .json(&body)
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status().as_u16(), 401, "{template}");
        }
        let resp = bare
            .delete(format!("{}{}", client.base, term_path(routes::TERM_CLOSE, &id)))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status().as_u16(), 401, "close");
        client.post_status(routes::SCRIPT_STOP, &json!({ "run_id": run["id"] })).await;
    })
    .await
    .expect("within the limit");
}

/// Test 5 (regression of the owner rule): another client's ordinary terminal is invisible to a different client, for
/// the stream and the snapshot as well, while the owner still reads it.
#[tokio::test]
async fn ordinary_terminal_stays_owner_only() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let owner = Client::pair(&server).await;
        let other = Client::pair(&server).await;
        let (status, created) = owner.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
        assert_eq!(status, 200, "{created}");
        let (status, info) = owner
            .post_json(
                routes::TERM_CREATE,
                &json!({ "session": created["id"], "sandbox": false, "shell": "/bin/sh" }),
            )
            .await;
        assert_eq!(status, 200, "{info}");
        let id = info["id"].as_str().expect("id").to_owned();

        assert_eq!(get(&other, &term_path(routes::TERM_SNAPSHOT, &id)).await.0, 404, "foreign snapshot");
        assert_eq!(first_stream_message(&server, &id, Some(&other.cookie)).await.expect_err("refused"), 404);
        assert_eq!(get(&owner, &term_path(routes::TERM_SNAPSHOT, &id)).await.0, 200, "the owner reads it");
        let first = first_stream_message(&server, &id, Some(&owner.cookie)).await.expect("owner stream");
        assert_eq!(first["type"], "snapshot");
    })
    .await
    .expect("within the limit");
}

/// Test 6: after the run ended the snapshot still answers (the terminal is kept until the reaper's idle grace) and
/// shows the output; an unknown id answers 404.
#[tokio::test]
async fn snapshot_answers_after_the_run_ended() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let starter = Client::pair(&server).await;
        let other = Client::pair(&server).await;
        let tmp = tempfile::tempdir().expect("tmp");
        let run = start_run(&starter, tmp.path(), "echo finished-output").await;
        let id = run["terminal_id"].as_str().expect("terminal id").to_owned();
        let deadline = Instant::now() + LIMIT;
        loop {
            let (_, out) =
                starter.post_json(routes::SCRIPT_OUTPUT, &json!({ "run_id": run["id"], "since": 0 })).await;
            if out["run"]["status"] != "running" {
                assert_eq!(out["run"]["status"], "succeeded");
                break;
            }
            assert!(Instant::now() < deadline, "run did not end");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let snap = snapshot_with(&other, &id, "finished-output").await;
        assert!(snap["seq"].as_u64().is_some());
        assert_eq!(get(&other, &term_path(routes::TERM_SNAPSHOT, "no-such-terminal")).await.0, 404);
    })
    .await
    .expect("within the limit");
}
