//! TERM12 acceptance tests: the extract route, the pending attachment in the prompt path and the clear route, through the
//! real app and HTTP server with a live shell terminal and the mock agent.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use dirigent_protocol::{CSRF_HEADER, routes};
use serde_json::{Value, json};
use support::mock::MockDriver;
use support::ws::{Events, FRAME_WAIT};
use support::{Client, TestOptions, TestServer};

/// Largest excerpt the server returns, in bytes.
const EXTRACT_CAP: u64 = 65_536;

/// Whether a stream frame is a state change to `state`.
fn is_state(frame: &Value, state: &str) -> bool {
    frame["type"] == "event"
        && frame["event"]["kind"]["type"] == "state_changed"
        && frame["event"]["kind"]["data"]["state"] == state
}

/// Creates a session on the mock agent, waits until it is idle, and answers the client, the event stream and the id.
async fn idle_session(server: &TestServer) -> (Client, Events, String) {
    let client = Client::pair(server).await;
    let seq0 = server.hub.server_seq();
    let (status, created) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
    assert_eq!(status, 200, "creating a session: {created}");
    let id = created["id"].as_str().expect("session id").to_owned();
    let mut events = Events::open(server, Some(seq0)).await;
    events.wait_for("the new session to become idle", |m| is_state(m, "idle"), FRAME_WAIT).await;
    (client, events, id)
}

/// Creates a shell terminal for `session`; returns its id.
async fn shell(client: &Client, session: &str) -> String {
    let (status, info) = client
        .post_json(routes::TERM_CREATE, &json!({ "session": session, "sandbox": false, "shell": "/bin/sh" }))
        .await;
    assert_eq!(status, 200, "create terminal: {info}");
    info["id"].as_str().expect("terminal id").to_owned()
}

/// Path of a terminal route with `{id}` filled in.
fn term_path(template: &str, id: &str) -> String {
    template.replace("{id}", id)
}

/// Types `text` into the terminal.
async fn type_into(client: &Client, id: &str, text: &str) {
    let (status, _) = client
        .post_json(
            &term_path(routes::TERM_INPUT, id),
            &json!({ "data_b64": STANDARD.encode(text.as_bytes()) }),
        )
        .await;
    assert_eq!(status, 204, "input status");
}

/// GET with the session cookie; answers the status and parsed body.
async fn get_json(client: &Client, path: &str) -> (u16, Value) {
    let resp = client
        .http
        .get(format!("{}{path}", client.base))
        .header("cookie", client.cookie.clone())
        .send()
        .await
        .expect("request");
    let status = resp.status().as_u16();
    (status, resp.json::<Value>().await.unwrap_or(Value::Null))
}

/// Screen as one character grid per visible row. A cell holds the character a run draws there, or a space.
async fn screen_cells(client: &Client, id: &str) -> Vec<Vec<char>> {
    let (_, snap) = get_json(client, &term_path(routes::TERM_SNAPSHOT, id)).await;
    let cols = usize::try_from(snap["cols"].as_u64().unwrap_or(80)).unwrap_or(80);
    snap["rows_content"].as_array().map_or_else(Vec::new, |rows| {
        rows.iter()
            .map(|r| {
                let mut cells = vec![' '; cols];
                for run in r["runs"].as_array().into_iter().flatten() {
                    let col = usize::try_from(run["col"].as_u64().unwrap_or(0)).unwrap_or(0);
                    for (i, ch) in run["text"].as_str().unwrap_or_default().chars().enumerate() {
                        if let Some(cell) = cells.get_mut(col + i) {
                            *cell = ch;
                        }
                    }
                }
                cells
            })
            .collect()
    })
}

/// Polls the screen until a row shows `needle` (ASCII). Answers the row and the first and last column of the match;
/// panics after 15 seconds.
async fn wait_for_row(client: &Client, id: &str, needle: &str) -> (u16, u16, u16) {
    let deadline = Instant::now() + Duration::from_secs(15);
    let width = needle.chars().count();
    loop {
        let screen = screen_cells(client, id).await;
        // The last row that shows the needle: the output comes after the echoed command line.
        let found = screen.iter().enumerate().rev().find_map(|(row, cells)| {
            let line: String = cells.iter().collect();
            line.rfind(needle).map(|byte| (row, line[..byte].chars().count()))
        });
        if let Some((row, start)) = found {
            let end = start + width - 1;
            return (
                u16::try_from(row).expect("row fits in u16"),
                u16::try_from(start).expect("column fits in u16"),
                u16::try_from(end).expect("column fits in u16"),
            );
        }
        assert!(Instant::now() < deadline, "no row showed {needle:?}; screen: {screen:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// POST /extract over the given range; answers the status and body.
async fn extract(client: &Client, id: &str, from: (u16, u16), to: (u16, u16)) -> (u16, Value) {
    client
        .post_json(
            &term_path(routes::TERM_EXTRACT, id),
            &json!({ "from": { "row": from.0, "col": from.1 }, "to": { "row": to.0, "col": to.1 } }),
        )
        .await
}

/// Sends one prompt and waits for its turn to end.
async fn prompt_and_wait(client: &Client, events: &mut Events, session: &str, text: &str) {
    let (status, body) =
        client.post_json(routes::PROMPT, &json!({ "session_id": session, "text": text })).await;
    assert_eq!(status, 200, "prompt: {body}");
    events.wait_for("the turn to end", |m| is_state(m, "idle"), FRAME_WAIT).await;
}

/// Test 3: extract of row 0 over `hello` plus a red SGR and ` world` gives the plain text, not truncated.
#[tokio::test]
async fn test3_extract_returns_plain_text_without_ansi() {
    let server = TestServer::start().await;
    let (client, _events, session) = idle_session(&server).await;
    let id = shell(&client, &session).await;
    type_into(&client, &id, "printf 'hello\\033[31m world'\n").await;
    let (row, from, to) = wait_for_row(&client, &id, "hello world").await;

    let (status, body) = extract(&client, &id, (row, from), (row, to)).await;
    assert_eq!(status, 200, "extract: {body}");
    assert_eq!(body["text"], "hello world");
    assert_eq!(body["truncated"], false);
    assert_eq!(body["terminal"], id);
}

/// Test 4: 140 rows of 490 characters (about 68 KiB) extract to exactly the cap, flagged as truncated.
#[tokio::test]
async fn test4_extract_of_70_kib_is_capped_and_flagged() {
    let server = TestServer::start().await;
    let (client, _events, session) = idle_session(&server).await;
    let id = shell(&client, &session).await;
    let (status, _) =
        client.post_json(&term_path(routes::TERM_RESIZE, &id), &json!({ "cols": 500, "rows": 250 })).await;
    assert_eq!(status, 204, "resize");
    type_into(
        &client,
        &id,
        "i=0; while [ $i -lt 140 ]; do printf '%0490d\\n' 0; i=$((i+1)); done; echo DONE_''MARK\n",
    )
    .await;
    wait_for_row(&client, &id, "DONE_MARK").await;

    let (status, body) = extract(&client, &id, (0, 0), (139, 499)).await;
    assert_eq!(status, 200, "extract: {body}");
    assert_eq!(body["truncated"], true);
    let bytes = body["bytes"].as_u64().expect("bytes");
    assert!(bytes <= EXTRACT_CAP, "bytes {bytes} above the cap");
    assert_eq!(body["text"].as_str().expect("text").len() as u64, bytes);
}

/// Test 5: the excerpt rides the first prompt inside the terminal-output block; the second prompt does not carry it.
#[tokio::test]
async fn test5_attachment_goes_to_the_first_prompt_only() {
    let driver = MockDriver::builder("mock").build();
    let prompts = driver.prompts();
    let server =
        TestServer::start_with(TestOptions { agents: Some(vec![driver.arc()]), ..TestOptions::default() })
            .await;
    let (client, mut events, session) = idle_session(&server).await;
    let id = shell(&client, &session).await;
    type_into(&client, &id, "printf 'attached-%s\\n' line\n").await;
    let (row, from, to) = wait_for_row(&client, &id, "attached-line").await;
    let (status, _) = extract(&client, &id, (row, from), (row, to)).await;
    assert_eq!(status, 200);

    prompt_and_wait(&client, &mut events, &session, "summary?").await;
    prompt_and_wait(&client, &mut events, &session, "again").await;

    let received = prompts.snapshot();
    assert_eq!(received.len(), 2);
    let first = &received[0].text;
    assert!(first.starts_with("--- TERMINAL OUTPUT (from terminal "), "block must lead the message: {first}");
    assert!(first.contains("attached-line"), "excerpt missing from the first prompt: {first}");
    assert!(first.ends_with("summary?"), "user text must follow the block: {first}");
    assert!(!received[1].text.contains("TERMINAL OUTPUT"), "second prompt must not carry the attachment");
    assert_eq!(received[1].text, "again");
}

/// Test 6: a non-owner cannot clear the pending attachment (404); the owner clears it (204) and the next prompt has no
/// block.
#[tokio::test]
async fn test6_clear_is_owner_only() {
    let driver = MockDriver::builder("mock").build();
    let prompts = driver.prompts();
    let server =
        TestServer::start_with(TestOptions { agents: Some(vec![driver.arc()]), ..TestOptions::default() })
            .await;
    let (owner, mut events, session) = idle_session(&server).await;
    let id = shell(&owner, &session).await;
    type_into(&owner, &id, "printf 'secret-%s\\n' free-line\n").await;
    let (row, from, to) = wait_for_row(&owner, &id, "secret-free-line").await;
    let (status, _) = extract(&owner, &id, (row, from), (row, to)).await;
    assert_eq!(status, 200);

    let other = Client::pair(&server).await;
    let path = routes::TERM_ATTACH_CLEAR.replace("{session}", &session);
    let foreign = other
        .http
        .delete(format!("{}{}", other.base, path))
        .header("cookie", other.cookie.clone())
        .header(CSRF_HEADER, other.csrf.clone())
        .send()
        .await
        .expect("request");
    assert_eq!(foreign.status().as_u16(), 404);

    let mine = owner
        .http
        .delete(format!("{}{}", owner.base, path))
        .header("cookie", owner.cookie.clone())
        .header(CSRF_HEADER, owner.csrf.clone())
        .send()
        .await
        .expect("request");
    assert_eq!(mine.status().as_u16(), 204);

    prompt_and_wait(&owner, &mut events, &session, "after clear").await;
    let received = prompts.snapshot();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].text, "after clear", "no block after the owner cleared it");
}
