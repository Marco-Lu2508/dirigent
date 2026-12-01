//! HI-H22b acceptance tests: `HISTORY_OPEN` opens a history session as a Dirigent session (H22 test 9). Runs on a
//! synthetic Claude Code store copied into a temporary directory; the agent is a mock named `claude-code`, so no real
//! agent or network is involved.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use std::path::Path;
use std::time::Duration;

use dirigent_history::{SourceEnv, SourceRegistry};
use dirigent_protocol::routes;
use serde_json::{Value, json};
use support::mock::MockDriver;
use support::{Client, TestOptions, TestServer};

const BASIC: &str = "0b9a1c2e-1111-4a5b-8c9d-000000000001";

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn key(id: &str) -> String {
    format!("claude-code:{id}")
}

/// A server whose history reads a copy of the Claude fixtures, with a mock `claude-code` agent to open sessions on.
/// Returns the temporary home too: the copied store lives under `<home>/claude/projects`.
async fn start() -> (TestServer, Client, tempfile::TempDir) {
    let home = tempfile::tempdir().unwrap();
    let claude = home.path().join("claude");
    std::fs::create_dir_all(&claude).unwrap();
    let fixtures =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../dirigent-history/tests/fixtures/claude/projects");
    copy_dir(&fixtures, &claude.join("projects"));
    let env =
        SourceEnv::new(Some(home.path().to_path_buf())).with_var("CLAUDE_CONFIG_DIR", claude.as_os_str());
    let options = TestOptions {
        agents: Some(vec![MockDriver::builder("claude-code").build().arc()]),
        configure: Some(Box::new(move |config| {
            config.history_enabled = true;
            config.history_env = Some(env);
        })),
        ..TestOptions::default()
    };
    let server = TestServer::start_with(options).await;
    let client = Client::pair(&server).await;
    let history = std::sync::Arc::clone(&server.history);
    let idle = tokio::task::spawn_blocking(move || history.wait_idle(Duration::from_secs(30))).await.unwrap();
    assert!(idle, "the first scan must finish");
    (server, client, home)
}

/// What the Claude source itself reads from the fixture store (the expected transcript items).
fn direct_items(projects: &Path, id: &str) -> Value {
    let env = SourceEnv::new(None).with_var("CLAUDE_CONFIG_DIR", projects.parent().unwrap().as_os_str());
    let registry = SourceRegistry::with_builtin_sources(&env);
    let source = registry.get(&"claude-code".into()).expect("claude source");
    let entry =
        source.scan().unwrap().into_iter().find(|e| e.location.path.to_string_lossy().contains(id)).unwrap();
    let loaded = source.load(&entry.location).unwrap();
    serde_json::to_value(&loaded.transcript.items).unwrap()
}

async fn open(client: &Client, history_key: &str) -> (u16, Value) {
    client.post_json(routes::HISTORY_OPEN, &json!({ "key": history_key })).await
}

#[tokio::test]
async fn h22b_9_open_creates_one_dirigent_session_with_the_fixture_transcript() {
    let (_server, client, home) = start().await;
    let expected = direct_items(&home.path().join("claude").join("projects"), BASIC);

    let (status, opened) = open(&client, &key(BASIC)).await;
    assert_eq!(status, 200, "{opened}");
    assert_eq!(opened["agent_id"], "claude-code");
    assert_eq!(opened["cwd"], "/home/dev/demo");
    assert_eq!(opened["agent_session_id"], BASIC);
    let id = opened["id"].as_str().expect("id").to_owned();

    let (status, transcript) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
    assert_eq!(status, 200, "{transcript}");
    assert_eq!(transcript["items"], expected, "the opened session starts with the history transcript");

    // Opening the same history session again returns the same Dirigent session, not a second one.
    let (status, again) = open(&client, &key(BASIC)).await;
    assert_eq!(status, 200, "{again}");
    assert_eq!(again["id"], opened["id"]);
    let (_, listed) = client.post_json(routes::LIST_SESSIONS, &json!({})).await;
    let linked = listed["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .filter(|s| s["agent_session_id"] == BASIC)
        .count();
    assert_eq!(linked, 1, "{listed}");
}

#[tokio::test]
async fn h22b_open_refuses_unknown_and_malformed_keys() {
    let (_server, client, _home) = start().await;
    let missing = key("0b9a1c2e-9999-4a5b-8c9d-000000000099");
    assert_eq!(open(&client, &missing).await.0, 404);
    assert_eq!(open(&client, "no-colon").await.0, 400);
    // A key that names a path must not open anything outside the store.
    assert_eq!(open(&client, "claude-code:../../etc/passwd").await.0, 404);
}
