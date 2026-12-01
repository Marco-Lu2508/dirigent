//! CV-16 acceptance tests: settings routes (get, validated merge patch, `SettingsChanged`) and the activity routes
//! (`activity/clear`). Tests use the mock agents and 127.0.0.1 only; no real agent and no network.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use dirigent_protocol::routes;
use dirigent_server::app::AppState;
use dirigent_server::config::ServerConfig;
use dirigent_server::hooks::{HookCtx, SessionHook};
use dirigent_server::prompt::{PromptCall, PromptOrigin, send_prompt};
use dirigent_store::Store;
use dirigent_types::{AgentId, SessionEventKind, SessionId, SessionState};
use futures::future::BoxFuture;
use serde_json::{Value, json};
use support::mock::MockDriver;
use support::{Client, TestServer};

/// Sets a flag when a batch with a `Failed` state reaches the hooks.
struct SawFailed(Arc<Mutex<bool>>);

impl SessionHook for SawFailed {
    fn after<'a>(
        &'a self,
        _ctx: &'a HookCtx<'a>,
        _id: &'a SessionId,
        batch: &'a [SessionEventKind],
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if batch.iter().any(|k| matches!(k, SessionEventKind::StateChanged(SessionState::Failed { .. })))
            {
                *self.0.lock().unwrap() = true;
            }
        })
    }
}

/// Regression: an agent that vanishes mid-turn records its `Failed` batch through the session hooks.
#[tokio::test]
async fn vanished_agent_batch_reaches_hooks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let seen = Arc::new(Mutex::new(false));
    let hooks: Vec<Arc<dyn SessionHook>> = vec![Arc::new(SawFailed(Arc::clone(&seen)))];
    let config = ServerConfig::new(dir.path().to_path_buf());
    let store = Store::open_in_memory().expect("store");
    let state = AppState::new_with_hooks(config, store, vec![MockDriver::new("mock", true).arc()], hooks);
    let info = state
        .sessions
        .create(AgentId::new("mock"), Some(dir.path().display().to_string()))
        .await
        .expect("create");
    for _ in 0..3000 {
        if state.store.get_session(&info.id).expect("read").is_some_and(|s| s.state == SessionState::Idle) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let call = PromptCall { text: "vanish".into(), attachments: vec![], origin: PromptOrigin::User };
    send_prompt(&state, &info.id, call).await.expect("prompt");
    for _ in 0..3000 {
        if *seen.lock().unwrap() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("hooks never saw the vanished agent's Failed batch");
}

/// Test 1a: get returns the defaults on a fresh server.
#[tokio::test]
async fn settings_get_returns_defaults() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, body) = client.post_json(routes::SETTINGS_GET, &json!({})).await;
    assert_eq!(status, 200);
    assert_eq!(body["conversation"]["auto_title"], json!(true));
}

/// Test 1b: a patch is returned and a second client sees `SettingsChanged` on its event stream.
#[tokio::test]
async fn settings_patch_is_returned_and_broadcast() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let mut events = support::ws::Events::open(&server, None).await;

    let patch = json!({ "conversation": { "auto_title": false } });
    let (status, body) = client.post_json(routes::SETTINGS_UPDATE, &json!({ "patch": patch })).await;
    assert_eq!(status, 200);
    assert_eq!(body["conversation"]["auto_title"], json!(false));

    let frame = events
        .wait_for(
            "settings_changed",
            |f| f["type"] == "global" && f["event"]["type"] == "settings_changed",
            std::time::Duration::from_secs(5),
        )
        .await;
    assert_eq!(frame["event"]["data"]["conversation"]["auto_title"], json!(false));

    let (_, after) = client.post_json(routes::SETTINGS_GET, &json!({})).await;
    assert_eq!(after["conversation"]["auto_title"], json!(false));
}

/// Test 2: refused patches answer 400 with the problem named, and nothing changes.
#[tokio::test]
async fn settings_refused_patches_are_400_and_change_nothing() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (_, before) = client.post_json(routes::SETTINGS_GET, &json!({})).await;

    let refused = [
        json!({ "patch": { "no_such_section": {} } }),
        json!({ "patch": { "conversation": { "auto_title": "yes" } } }),
        json!({ "patch": { "attachments": { "max_per_message": 0 } } }),
        json!({ "patch": [1, 2, 3] }),
    ];
    for body in refused {
        let (status, _) = client.post_status(routes::SETTINGS_UPDATE, &body).await;
        assert_eq!(status.as_u16(), 400, "refused: {body}");
    }

    let (_, after): (u16, Value) = client.post_json(routes::SETTINGS_GET, &json!({})).await;
    assert_eq!(before, after, "settings unchanged after refused patches");
}

/// Test 3: `null` resets a key to its default.
#[tokio::test]
async fn settings_null_resets_a_key() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    client
        .post_json(routes::SETTINGS_UPDATE, &json!({ "patch": { "conversation": { "auto_title": false } } }))
        .await;
    let (status, body) = client
        .post_json(routes::SETTINGS_UPDATE, &json!({ "patch": { "conversation": { "auto_title": null } } }))
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["conversation"]["auto_title"], json!(true));
}

/// Test 3b: two concurrent patches on different keys both land.
#[tokio::test]
async fn concurrent_settings_patches_both_land() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let patch_a = json!({ "patch": { "conversation": { "auto_title": false } } });
    let patch_b = json!({ "patch": { "conversation": { "expand_thoughts": true } } });
    let a = client.post_json(routes::SETTINGS_UPDATE, &patch_a);
    let b = client.post_json(routes::SETTINGS_UPDATE, &patch_b);
    let ((sa, _), (sb, _)) = tokio::join!(a, b);
    assert_eq!((sa, sb), (200, 200));
    let (_, now) = client.post_json(routes::SETTINGS_GET, &json!({})).await;
    assert_eq!(now["conversation"]["auto_title"], json!(false));
    assert_eq!(now["conversation"]["expand_thoughts"], json!(true));
}

/// Test 8 (auth): settings and activity routes answer 401 without a cookie and 403 without the CSRF header.
#[tokio::test]
async fn settings_and_activity_routes_require_session_and_csrf() {
    let server = TestServer::start().await;
    let http = reqwest::Client::new();
    for path in [routes::SETTINGS_GET, routes::SETTINGS_UPDATE, routes::ACTIVITY_CLEAR] {
        let no_cookie = http.post(server.url(path)).json(&json!({})).send().await.expect("request");
        assert_eq!(no_cookie.status().as_u16(), 401, "no cookie on {path}");
    }

    let client = Client::pair(&server).await;
    for path in [routes::SETTINGS_GET, routes::SETTINGS_UPDATE, routes::ACTIVITY_CLEAR] {
        let no_csrf = client
            .http
            .post(format!("{}{}", client.base, path))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body("{}")
            .send()
            .await
            .expect("request");
        assert_eq!(no_csrf.status().as_u16(), 403, "no CSRF header on {path}");
    }
}

/// Test 5: from an accepted prompt to `StateChanged(Running)`, and from a permission request to
/// `StateChanged(AwaitingPermission)`, each under one second. Measured on the client's own clock around the
/// WebSocket waits. The stream replays from before the session was created, so no event can be missed.
#[tokio::test]
async fn turn_state_latency_under_one_second() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let seq0 = server.hub.server_seq();
    let id = new_session(&client).await;
    let mut events = support::ws::Events::open(&server, Some(seq0)).await;
    let is_for = |frame: &Value| frame["type"] == "event" && frame["event"]["session_id"] == id.as_str();
    let is_state = |frame: &Value, state: &str| {
        is_for(frame)
            && frame["event"]["kind"]["type"] == "state_changed"
            && frame["event"]["kind"]["data"]["state"] == state
    };
    events.wait_for("the session to become idle", |f| is_state(f, "idle"), Duration::from_secs(10)).await;

    // The clock starts when the server has accepted the prompt (the 200 answer), not when the request was sent.
    let (status, body) =
        client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "hello" })).await;
    assert_eq!(status, 200, "prompt: {body}");
    let accepted = std::time::Instant::now();
    events.wait_for("state running", |f| is_state(f, "running"), Duration::from_secs(5)).await;
    let to_running = accepted.elapsed();
    assert!(to_running < Duration::from_secs(1), "accepted prompt to running took {to_running:?}");
    // The mock turn finishes on its own; wait for the session to be idle before the next measurement.
    events.wait_for("the first turn to finish", |f| is_state(f, "idle"), Duration::from_secs(5)).await;

    // Permission: the request is seen on the stream, then the clock runs to `AwaitingPermission`.
    let (status, body) =
        client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "please ask permission" })).await;
    assert_eq!(status, 200, "prompt: {body}");
    let request = events
        .wait_for(
            "permission request",
            |f| {
                is_for(f)
                    && f["event"]["kind"]["type"] == "item_added"
                    && f["event"]["kind"]["data"]["type"] == "permission_request"
            },
            Duration::from_secs(5),
        )
        .await;
    let requested = std::time::Instant::now();
    events
        .wait_for("state awaiting permission", |f| is_state(f, "awaiting_permission"), Duration::from_secs(5))
        .await;
    let to_awaiting = requested.elapsed();
    assert!(to_awaiting < Duration::from_secs(1), "permission request to awaiting took {to_awaiting:?}");

    // Answer the request so the turn finishes.
    let request_id = request["event"]["kind"]["data"]["id"].as_str().expect("permission id").to_owned();
    let (status, _) = client
        .post_json(
            routes::ANSWER_PERMISSION,
            &json!({ "session_id": id, "request_id": request_id, "option_id": "allow" }),
        )
        .await;
    assert_eq!(status, 200);
}

/// Test 6: clearing an unknown id answers 404; clearing again is a quiet success.
#[tokio::test]
async fn activity_clear_unknown_id_is_404_and_empty_clear_is_quiet() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, _) =
        client.post_json(routes::ACTIVITY_CLEAR, &json!({ "session_ids": ["does-not-exist"] })).await;
    assert_eq!(status, 404);

    let (status, body) = client.post_json(routes::ACTIVITY_CLEAR, &json!({ "session_ids": [] })).await;
    assert_eq!(status, 200);
    assert_eq!(body["ok"], json!(true));
    let (status, _) = client.post_json(routes::ACTIVITY_CLEAR, &json!({ "session_ids": [] })).await;
    assert_eq!(status, 200);
}

/// Creates a session on the mock agent and returns its id.
async fn new_session(client: &Client) -> String {
    let (status, body) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
    assert_eq!(status, 200, "create: {body}");
    body["id"].as_str().expect("session id").to_owned()
}

/// Sends a prompt into a session.
async fn prompt(client: &Client, id: &str, text: &str) {
    let (status, body) = client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": text })).await;
    assert_eq!(status, 200, "prompt: {body}");
}

/// Polls the session listing until `id` is stored in state `want`, for up to about 30 seconds.
async fn wait_listed_state(client: &Client, id: &str, want: &str) {
    for _ in 0..3000 {
        let (_, body) = client.post_json(routes::LIST_SESSIONS, &json!({})).await;
        let found = body["sessions"].as_array().into_iter().flatten().find(|s| s["id"] == id);
        if found.is_some_and(|s| s["state"]["state"] == want) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("{id} never listed as {want}");
}

/// The activity mark of a session as listed, polling up to 30 seconds for it to appear (generous: a loaded CI machine
/// stalls for seconds, and the limit only bounds a hang).
async fn activity_of(client: &Client, id: &str) -> Value {
    for _ in 0..3000 {
        let (_, body) = client.post_json(routes::LIST_SESSIONS, &json!({})).await;
        let found = body["sessions"].as_array().into_iter().flatten().find(|s| s["id"] == id);
        if let Some(mark) = found.and_then(|s| s.get("activity")).filter(|a| !a.is_null()) {
            return mark.clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("no activity mark for {id}");
}

/// Test 4: a finished turn is marked `finished` and unhandled; `error` and `vanish` give `failed`.
#[tokio::test]
async fn activity_marks_finished_and_failed_turns() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;

    let done = new_session(&client).await;
    prompt(&client, &done, "hello").await;
    let mark = activity_of(&client, &done).await;
    assert_eq!(mark["outcome"], "finished");
    assert_eq!(mark["unhandled"], json!(true));

    let errored = new_session(&client).await;
    prompt(&client, &errored, "error").await;
    assert_eq!(activity_of(&client, &errored).await["outcome"], "failed");

    let vanished = new_session(&client).await;
    prompt(&client, &vanished, "vanish").await;
    assert_eq!(activity_of(&client, &vanished).await["outcome"], "failed");
}

/// Test 4b: a cancelled turn is marked `cancelled`.
#[tokio::test]
async fn activity_marks_cancelled_turn() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let id = new_session(&client).await;
    prompt(&client, &id, "slow").await;
    let (status, _) = client.post_json(routes::CANCEL, &json!({ "session_id": id })).await;
    assert_eq!(status, 200);
    assert_eq!(activity_of(&client, &id).await["outcome"], "cancelled");
}

/// Test 6: clearing one entry clears it; clearing again is quiet; a running session answers 409; unknown 404.
#[tokio::test]
async fn activity_clear_one_and_refusals() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let done = new_session(&client).await;
    prompt(&client, &done, "hello").await;
    activity_of(&client, &done).await;

    let (status, _) = client.post_json(routes::ACTIVITY_CLEAR, &json!({ "session_ids": [done] })).await;
    assert_eq!(status, 200);
    assert_eq!(activity_of(&client, &done).await["unhandled"], json!(false));
    let (status, _) = client.post_json(routes::ACTIVITY_CLEAR, &json!({ "session_ids": [done] })).await;
    assert_eq!(status, 200, "clearing again is quiet");

    let running = new_session(&client).await;
    prompt(&client, &running, "slow").await;
    let (status, _) = client.post_json(routes::ACTIVITY_CLEAR, &json!({ "session_ids": [running] })).await;
    assert_eq!(status, 409, "explicit id of a running session");
    let (status, _) = client.post_json(routes::ACTIVITY_CLEAR, &json!({ "session_ids": [] })).await;
    assert_eq!(status, 200, "clear-all leaves the running session alone");
    client.post_json(routes::CANCEL, &json!({ "session_id": running })).await;
}

/// Test 7: handled and unhandled marks survive a restart; a session left running gets an unhandled `failed` mark.
#[tokio::test]
async fn activity_marks_survive_restart() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let done = new_session(&client).await;
    prompt(&client, &done, "hello").await;
    activity_of(&client, &done).await;
    let kept = new_session(&client).await;
    prompt(&client, &kept, "hello").await;
    activity_of(&client, &kept).await;
    let (status, _) = client.post_json(routes::ACTIVITY_CLEAR, &json!({ "session_ids": [done] })).await;
    assert_eq!(status, 200);
    let running = new_session(&client).await;
    prompt(&client, &running, "slow").await;
    // The stored state trails the accepted prompt by a moment; this test is about a session stored as running.
    wait_listed_state(&client, &running, "running").await;

    let dir = server.shutdown();
    let server = TestServer::start_on(Some(dir)).await;
    let client = Client::pair(&server).await;
    assert_eq!(activity_of(&client, &done).await["unhandled"], json!(false));
    assert_eq!(activity_of(&client, &kept).await["unhandled"], json!(true));
    let mark = activity_of(&client, &running).await;
    assert_eq!(mark["outcome"], "failed");
    assert_eq!(mark["unhandled"], json!(true));
}
