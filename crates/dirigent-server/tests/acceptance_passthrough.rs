//! XP-SV acceptance: the pass-through session routes reach the live session's command channel.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;
mod xpsv_support;

use std::time::Duration;

use dirigent_protocol::routes;
use serde_json::{Value, json};
use support::{Client, TestOptions, TestServer};
use xpsv_support::{Probe, XpDriver, code_name, snapshot};

async fn start() -> (TestServer, Client, Probe, String) {
    let xp = XpDriver::new("xp", true);
    let probe = xp.probe();
    let server =
        TestServer::start_with(TestOptions { agents: Some(vec![xp.arc()]), ..TestOptions::default() }).await;
    let client = Client::pair(&server).await;
    let (status, created) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "xp" })).await;
    assert_eq!(status, 200, "{created}");
    let id = created["id"].as_str().expect("id").to_owned();
    // The command channel exists once the driver started; the first control call retries until it does.
    for _ in 0..600 {
        let (status, _) = client
            .post_json(
                routes::SESSION_CONTROL,
                &json!({ "session_id": id, "control_id": "probe", "value": { "toggle": true } }),
            )
            .await;
        if status == 200 {
            return (server, client, probe, id);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the session never became live");
}

async fn post(client: &Client, path: &str, body: Value) -> (u16, String) {
    let (status, error) = client.post_status(path, &body).await;
    (status.as_u16(), error.as_ref().map_or_else(String::new, code_name))
}

/// Test 1: each route sends exactly one matching command to the live session and answers with the driver's result.
#[tokio::test]
async fn routes_send_one_command_each() {
    let (_server, client, probe, id) = start().await;
    let before = snapshot(&probe.commands).len();

    let (status, ack) = client
        .post_json(
            routes::SESSION_CONTROL,
            &json!({ "session_id": id, "control_id": "model", "value": { "select": "fast" } }),
        )
        .await;
    assert_eq!((status, ack), (200, json!({ "ok": true })));
    let (status, _) = client
        .post_json(
            routes::ANSWER_QUESTION,
            &json!({ "session_id": id, "request_id": "q1", "answer": { "outcome": "answered", "answers": ["yes"] } }),
        )
        .await;
    assert_eq!(status, 200);
    let (status, _) = client
        .post_json(
            routes::SUBAGENT_ACTION,
            &json!({ "session_id": id, "subagent_id": "sub1", "action": { "type": "cancel" } }),
        )
        .await;
    assert_eq!(status, 200);
    let (status, result) = client
        .post_json(
            routes::SESSION_EXTENSION,
            &json!({ "session_id": id, "command": { "type": "refine", "data": { "instructions": "tighter" } } }),
        )
        .await;
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["type"], "done");

    let seen = snapshot(&probe.commands);
    let new = &seen[before..];
    assert_eq!(new.len(), 4, "{new:?}");
    assert!(new[0].starts_with("control model"), "{new:?}");
    assert!(new[1].starts_with("question q1") && new[1].contains("yes"), "{new:?}");
    assert!(new[2].starts_with("subagent sub1"), "{new:?}");
    assert!(new[3].starts_with("extension") && new[3].contains("tighter"), "{new:?}");
}

/// Test 2: an unknown session is 404 and nothing reaches any driver.
#[tokio::test]
async fn unknown_session_is_not_found() {
    let (_server, client, probe, _id) = start().await;
    let before = snapshot(&probe.commands).len();
    let ghost = "ses_does_not_exist";
    for (path, body) in [
        (
            routes::SESSION_CONTROL,
            json!({ "session_id": ghost, "control_id": "m", "value": { "toggle": true } }),
        ),
        (
            routes::ANSWER_QUESTION,
            json!({ "session_id": ghost, "request_id": "q", "answer": { "outcome": "declined" } }),
        ),
        (
            routes::SUBAGENT_ACTION,
            json!({ "session_id": ghost, "subagent_id": "s", "action": { "type": "cancel" } }),
        ),
        (
            routes::SESSION_EXTENSION,
            json!({ "session_id": ghost, "command": { "type": "refine", "data": {} } }),
        ),
    ] {
        assert_eq!(post(&client, path, body).await, (404, "not_found".to_owned()), "{path}");
    }
    assert_eq!(snapshot(&probe.commands).len(), before);
}

/// Test 3: driver answers map per the contract: `Unsupported` 422, `Busy` 409, `Closed` 404, `Rejected` 400,
/// `AuthRequired` 424.
#[tokio::test]
async fn driver_errors_map_to_the_contract_status() {
    let (_server, client, _probe, id) = start().await;
    for (word, http, code) in [
        ("unsupported", 422, "unsupported"),
        ("busy", 409, "conflict"),
        ("closed", 404, "not_found"),
        ("reject", 400, "bad_request"),
        ("auth", 424, "agent_auth_required"),
    ] {
        let control = json!({ "session_id": id, "control_id": word, "value": { "toggle": true } });
        assert_eq!(post(&client, routes::SESSION_CONTROL, control).await, (http, code.to_owned()), "{word}");
        let sub = json!({ "session_id": id, "subagent_id": word, "action": { "type": "cancel" } });
        assert_eq!(post(&client, routes::SUBAGENT_ACTION, sub).await, (http, code.to_owned()), "{word}");
        let question = json!({ "session_id": id, "request_id": word, "answer": { "outcome": "cancelled" } });
        assert_eq!(post(&client, routes::ANSWER_QUESTION, question).await, (http, code.to_owned()), "{word}");
    }
}
