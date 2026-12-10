//! Wave 6 checkpoints: a prompt snapshots the workspace before the turn runs;
//! rollback restores the snapshot and removes files created afterwards.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use dirigent_protocol::routes;
use serde_json::json;
use support::ws::Events;
use support::{Client, TestServer};

/// Waits until a frame carries this session state.
fn is_state(frame: &serde_json::Value, state: &str) -> bool {
    frame["type"] == "event"
        && frame["event"]["kind"]["type"] == "state_changed"
        && frame["event"]["kind"]["data"]["state"] == state
}

const FRAME_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// Creates a session in `cwd` on the mock agent and waits for idle.
async fn idle_session(server: &TestServer, cwd: &std::path::Path) -> (Client, Events, String) {
    let client = Client::pair(server).await;
    let seq0 = server.hub.server_seq();
    let (status, created) = client
        .post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock", "cwd": cwd.display().to_string() }))
        .await;
    assert_eq!(status, 200, "create: {created}");
    let id = created["id"].as_str().unwrap().to_owned();
    let mut events = Events::open(server, Some(seq0)).await;
    events.wait_for("the new session to become idle", |m| is_state(m, "idle"), FRAME_WAIT).await;
    (client, events, id)
}

#[tokio::test]
async fn checkpoint_before_prompt_and_rollback_restores() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("notes.txt"), "before").unwrap();
    let server = TestServer::start().await;
    let (client, mut events, session_id) = idle_session(&server, workspace.path()).await;

    // No checkpoints before the first prompt.
    let (status, listed) = client.post_json(routes::CHECKPOINTS, &json!({ "session_id": session_id })).await;
    assert_eq!(status, 200);
    assert_eq!(listed["checkpoints"].as_array().unwrap().len(), 0);

    // A prompt snapshots the workspace before the turn runs.
    let (status, _) =
        client.post_json(routes::PROMPT, &json!({ "session_id": session_id, "text": "change notes" })).await;
    assert_eq!(status, 200);
    events.wait_for("the turn to finish", |m| is_state(m, "idle"), FRAME_WAIT).await;

    let (status, listed) = client.post_json(routes::CHECKPOINTS, &json!({ "session_id": session_id })).await;
    assert_eq!(status, 200);
    let checkpoints = listed["checkpoints"].as_array().unwrap();
    assert_eq!(checkpoints.len(), 1, "one snapshot before the turn: {listed}");
    assert_eq!(checkpoints[0]["file_count"], 1);
    let checkpoint_id = checkpoints[0]["id"].as_str().unwrap().to_owned();

    // Mutate the workspace the way an agent would.
    std::fs::write(workspace.path().join("notes.txt"), "after").unwrap();
    std::fs::write(workspace.path().join("new.txt"), "created later").unwrap();

    // Rollback restores the prompt-time state and deletes the later file.
    let (status, response) = client
        .post_json(
            routes::CHECKPOINT_ROLLBACK,
            &json!({ "session_id": session_id, "checkpoint_id": checkpoint_id }),
        )
        .await;
    assert_eq!(status, 200, "rollback: {response}");
    assert_eq!(response["restored_files"], 1);
    assert_eq!(response["removed_files"], 1);
    assert_eq!(std::fs::read_to_string(workspace.path().join("notes.txt")).unwrap(), "before");
    assert!(!workspace.path().join("new.txt").exists(), "file created after the snapshot is removed");

    // An unknown checkpoint id is a 404, never a silent success.
    let (status, _) = client
        .post_json(
            routes::CHECKPOINT_ROLLBACK,
            &json!({ "session_id": session_id, "checkpoint_id": "cp-nope" }),
        )
        .await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn checkpoints_of_unknown_session_are_not_found() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, _) =
        client.post_json(routes::CHECKPOINTS, &json!({ "session_id": "no-such-session" })).await;
    assert_eq!(status, 404);
}
