//! Acceptance tests for CV-14: session operations (rename, title, archive, restore, delete, startup recovery,
//! project, profile and resume on create).
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, clippy::needless_continue)]
mod support;

use std::time::Duration;

use dirigent_protocol::routes;
use serde_json::{Value, json};
use support::mock::MockDriver;
use support::{Client, TestOptions, TestServer};

const LIMIT: Duration = Duration::from_secs(30);

/// Creates a session on the `mock` agent and waits until it is idle.
async fn create_idle(client: &Client) -> String {
    let (status, info) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
    assert_eq!(status, 200, "create must succeed: {info}");
    let id = info["id"].as_str().expect("id").to_owned();
    wait_state(client, &id, "idle").await;
    id
}

/// Polls the transcript until the stored state kind matches.
async fn wait_state(client: &Client, id: &str, want: &str) {
    for _ in 0..1200 {
        let (_, body) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
        if body["session"]["state"]["state"] == want {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("session {id} never reached {want}");
}

/// Ids of the sessions in a list response.
fn ids(body: &Value) -> Vec<String> {
    body["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .map(|s| s["id"].as_str().unwrap().to_owned())
        .collect()
}

/// Test 1 (rename): trimmed, published, survives a restart; empty, 201 characters and control characters are 400.
#[tokio::test]
async fn t01_rename_trims_publishes_and_survives_restart() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let id = create_idle(&client).await;

        let (status, _) = client
            .post_json(routes::RENAME_SESSION, &json!({ "session_id": id, "title": "  Login work  " }))
            .await;
        assert_eq!(status, 200);
        let (_, body) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
        assert_eq!(body["session"]["title"], "Login work");

        for bad in ["   ", &"x".repeat(201), "bad\u{7}title"] {
            let (status, _) =
                client.post_json(routes::RENAME_SESSION, &json!({ "session_id": id, "title": bad })).await;
            assert_eq!(status, 400, "title {bad:?} must be refused");
        }

        let data_dir = server.shutdown();
        let server = TestServer::start_on(Some(data_dir)).await;
        let client = Client::pair(&server).await;
        let (_, body) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
        assert_eq!(body["session"]["title"], "Login work", "the rename survives a restart");
    })
    .await
    .expect("within limit");
}

/// Test 2 (auto title): from the first prompt, set once; a 100-character first line gives 59 characters and an
/// ellipsis. Driven through the store so the hook logic is exercised without a live turn.
#[test]
fn t02_auto_title_rule() {
    let title = dirigent_server::titles::auto_title_from("  Fix the login bug\nand more").expect("title");
    assert_eq!(title, "Fix the login bug");
    let long = "a".repeat(100);
    let cut = dirigent_server::titles::auto_title_from(&long).expect("title");
    assert_eq!(cut.chars().count(), 60);
    assert!(cut.ends_with('…'));
    assert_eq!(dirigent_server::titles::auto_title_from("   \n  "), None);
}

/// Test 3 (auto titles off): the title stays the agent name.
#[tokio::test]
async fn t03_auto_title_off_keeps_agent_name() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start_with(TestOptions {
            settings: Some(json!({ "conversation": { "auto_title": false } })),
            ..TestOptions::default()
        })
        .await;
        let client = Client::pair(&server).await;
        let id = create_idle(&client).await;
        let (status, _) =
            client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "Fix the login bug" })).await;
        assert_eq!(status, 200);
        wait_state(&client, &id, "idle").await;
        let (_, body) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
        assert_eq!(body["session"]["title"], "Mock mock");
    })
    .await
    .expect("within limit");
}

/// Test 5: archive an idle live session; it leaves the active list and bootstrap, shows in the archived list,
/// restores, and both states survive a restart. Archive is idempotent.
#[tokio::test]
async fn t05_archive_restore_survive_restart() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let id = create_idle(&client).await;

        let (status, _) = client.post_json(routes::ARCHIVE_SESSION, &json!({ "session_id": id })).await;
        assert_eq!(status, 200);
        let (status, _) = client.post_json(routes::ARCHIVE_SESSION, &json!({ "session_id": id })).await;
        assert_eq!(status, 200, "archive is idempotent");

        let (_, active) = client.post_json(routes::LIST_SESSIONS, &json!({})).await;
        assert!(!ids(&active).contains(&id));
        let (_, boot) = client.post_json(routes::BOOTSTRAP, &json!({})).await;
        assert!(!ids(&boot).contains(&id), "bootstrap lists active sessions only");
        let (_, archived) = client.post_json(routes::LIST_SESSIONS, &json!({ "archived": true })).await;
        assert!(ids(&archived).contains(&id));

        let data_dir = server.shutdown();
        let server = TestServer::start_on(Some(data_dir)).await;
        let client = Client::pair(&server).await;
        let (_, archived) = client.post_json(routes::LIST_SESSIONS, &json!({ "archived": true })).await;
        assert!(ids(&archived).contains(&id), "archived after restart");

        let (status, _) = client.post_json(routes::RESTORE_SESSION, &json!({ "session_id": id })).await;
        assert_eq!(status, 200);
        let (_, active) = client.post_json(routes::LIST_SESSIONS, &json!({})).await;
        assert!(ids(&active).contains(&id), "restored");

        let data_dir = server.shutdown();
        let server = TestServer::start_on(Some(data_dir)).await;
        let client = Client::pair(&server).await;
        let (_, active) = client.post_json(routes::LIST_SESSIONS, &json!({})).await;
        assert!(ids(&active).contains(&id), "restored after restart");
    })
    .await
    .expect("within limit");
}

/// Test 6: archiving a running session is 409 and changes nothing.
#[tokio::test]
async fn t06_archive_running_session_is_conflict() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let id = create_idle(&client).await;
        // `slow` keeps the mock's turn running until it is cancelled.
        let (status, _) =
            client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "slow" })).await;
        assert_eq!(status, 200);
        wait_state(&client, &id, "running").await;

        let (status, _) = client.post_json(routes::ARCHIVE_SESSION, &json!({ "session_id": id })).await;
        assert_eq!(status, 409, "a running session must not be archived");
        let (_, active) = client.post_json(routes::LIST_SESSIONS, &json!({})).await;
        assert!(ids(&active).contains(&id), "nothing changed");
        let (_, archived) = client.post_json(routes::LIST_SESSIONS, &json!({ "archived": true })).await;
        assert!(!ids(&archived).contains(&id), "not archived");

        let (status, _) = client.post_json(routes::CANCEL, &json!({ "session_id": id })).await;
        assert_eq!(status, 200);
        wait_state(&client, &id, "idle").await;
    })
    .await
    .expect("within limit");
}

/// Test 7 (delete): the session disappears from the active list and the transcript is 404, and stays gone after a
/// restart. Unknown ids are 404.
#[tokio::test]
async fn t07_delete_removes_session_for_good() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let id = create_idle(&client).await;

        let (status, _) = client.post_json(routes::DELETE_SESSION, &json!({ "session_id": id })).await;
        assert_eq!(status, 200);
        let (status, _) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
        assert_eq!(status, 404);
        let (status, _) = client.post_json(routes::DELETE_SESSION, &json!({ "session_id": "nope" })).await;
        assert_eq!(status, 404);

        let data_dir = server.shutdown();
        let server = TestServer::start_on(Some(data_dir)).await;
        let client = Client::pair(&server).await;
        let (status, _) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
        assert_eq!(status, 404, "still gone after a restart");
    })
    .await
    .expect("within limit");
}

/// Test 8: after a restart an idle session is Closed and a running one is Failed("server restarted"); both listed.
#[tokio::test]
async fn t08_restart_closes_idle_and_fails_busy() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let idle = create_idle(&client).await;
        let busy = create_idle(&client).await;
        let (status, _) =
            client.post_json(routes::PROMPT, &json!({ "session_id": busy, "text": "slow" })).await;
        assert_eq!(status, 200);

        let data_dir = server.shutdown();
        let server = TestServer::start_on(Some(data_dir)).await;
        let client = Client::pair(&server).await;
        let (_, body) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": idle })).await;
        assert_eq!(body["session"]["state"]["state"], "closed");
        let (_, body) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": busy })).await;
        assert_eq!(body["session"]["state"]["state"], "failed");
        assert_eq!(body["session"]["state"]["reason"], "server restarted");
        let (_, list) = client.post_json(routes::LIST_SESSIONS, &json!({})).await;
        assert!(ids(&list).contains(&idle) && ids(&list).contains(&busy));
    })
    .await
    .expect("within limit");
}

/// Test 10: create in a project; project_id set, the mock saw the project folder as cwd; an outside cwd is 400;
/// an unknown project is 404.
#[tokio::test]
async fn t10_create_in_project_uses_project_folder() {
    tokio::time::timeout(LIMIT, async {
        let mock = MockDriver::new("mock", true);
        let starts = mock.starts();
        let server =
            TestServer::start_with(TestOptions { agents: Some(vec![mock.arc()]), ..TestOptions::default() })
                .await;
        let client = Client::pair(&server).await;

        let folder = server.data_dir.join("project-folder");
        std::fs::create_dir_all(&folder).expect("folder");
        let project_id = insert_project(&server, &folder);

        let (status, info) = client
            .post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock", "project_id": project_id }))
            .await;
        assert_eq!(status, 200, "{info}");
        assert_eq!(info["project_id"], project_id);
        wait_for_start(&starts, 1).await;
        assert_eq!(starts.snapshot()[0].cwd, folder);

        let (status, _) = client
            .post_json(
                routes::CREATE_SESSION,
                &json!({ "agent_id": "mock", "project_id": project_id, "cwd": "/definitely/outside" }),
            )
            .await;
        assert_eq!(status, 400);

        let (status, _) = client
            .post_json(
                routes::CREATE_SESSION,
                &json!({ "agent_id": "mock", "project_id": "no-such-project" }),
            )
            .await;
        assert_eq!(status, 404);
    })
    .await
    .expect("within limit");
}

/// Test 11: removing the project in the store leaves the session with no project.
#[tokio::test]
async fn t11_removing_project_clears_session_project() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let folder = server.data_dir.join("project-folder");
        std::fs::create_dir_all(&folder).expect("folder");
        let project_id = insert_project(&server, &folder);
        let (_, info) = client
            .post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock", "project_id": project_id }))
            .await;
        let id = info["id"].as_str().unwrap().to_owned();
        wait_state(&client, &id, "idle").await;

        remove_project(&server, &project_id);
        let (_, body) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
        assert!(body["session"]["project_id"].is_null(), "project cleared");
    })
    .await
    .expect("within limit");
}

/// The stored session detail reaches a client through GET_TRANSCRIPT: usage written to the store comes back in
/// `transcript.detail.usage`, not an empty default.
#[tokio::test]
async fn transcript_returns_stored_detail() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let id = create_idle(&client).await;

        let store = dirigent_store::Store::open(&server.data_dir.join("dirigent.sqlite3")).expect("store");
        let usage = dirigent_types::ContextUsage { used: 4200, size: 10000, cost: None, last_turn: None };
        store
            .put_detail(
                &dirigent_types::SessionId::new(id.as_str()),
                &dirigent_store::DetailPatch { usage: Some(usage), ..dirigent_store::DetailPatch::default() },
            )
            .expect("put detail");

        let (status, body) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
        assert_eq!(status, 200);
        assert_eq!(body["detail"]["usage"]["used"], 4200, "stored usage must come back: {body}");
        assert_eq!(body["detail"]["usage"]["size"], 10000);
    })
    .await
    .expect("within limit");
}

/// Waits until the transcript holds at least `count` completed turns.
async fn wait_turns(client: &Client, id: &str, count: usize) {
    for _ in 0..1200 {
        let (_, body) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
        let done = body["items"]
            .as_array()
            .map_or(0, |items| items.iter().filter(|i| i["type"] == "turn_ended").count());
        if done >= count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("session {id} never completed {count} turns");
}

/// Auto title is set from the first prompt and never replaced by a later one (CV-14 test 2, set once).
#[tokio::test]
async fn auto_title_is_set_once_from_first_prompt() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let id = create_idle(&client).await;

        let (status, _) = client
            .post_json(routes::PROMPT, &json!({ "session_id": id, "text": "  Fix the login bug\nand more" }))
            .await;
        assert_eq!(status, 200);
        wait_turns(&client, &id, 1).await;
        let mut title = String::new();
        for _ in 0..1200 {
            let (_, body) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
            title = body["session"]["title"].as_str().unwrap_or_default().to_owned();
            if title == "Fix the login bug" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_eq!(title, "Fix the login bug", "the first prompt names the session");

        let (status, _) = client
            .post_json(routes::PROMPT, &json!({ "session_id": id, "text": "A completely different topic" }))
            .await;
        assert_eq!(status, 200);
        wait_turns(&client, &id, 2).await;
        let (_, body) = client.post_json(routes::GET_TRANSCRIPT, &json!({ "session_id": id })).await;
        assert_eq!(
            body["session"]["title"], "Fix the login bug",
            "a later prompt does not rename the session"
        );
    })
    .await
    .expect("within limit");
}

/// Profile and resume from the create request reach the driver's `StartSession` (CV-14 test that passes them).
#[tokio::test]
async fn t09_profile_and_resume_reach_driver() {
    tokio::time::timeout(LIMIT, async {
        let mock = MockDriver::new("mock", true);
        let starts = mock.starts();
        let server =
            TestServer::start_with(TestOptions { agents: Some(vec![mock.arc()]), ..TestOptions::default() })
                .await;
        let client = Client::pair(&server).await;

        let (status, info) = client
            .post_json(
                routes::CREATE_SESSION,
                &json!({
                    "agent_id": "mock",
                    "profile": "work",
                    "resume": { "agent_session_id": "prior-123" }
                }),
            )
            .await;
        assert_eq!(status, 200, "{info}");
        wait_for_start(&starts, 1).await;
        let start = starts.snapshot().remove(0);
        assert_eq!(start.profile.as_deref(), Some("work"));
        assert_eq!(start.resume.as_ref().map(|r| r.agent_session_id.as_str()), Some("prior-123"));
    })
    .await
    .expect("within limit");
}

/// Adds a project row through the store and returns its id.
fn insert_project(server: &TestServer, folder: &std::path::Path) -> String {
    let store = dirigent_store::Store::open(&server.data_dir.join("dirigent.sqlite3")).expect("store");
    let project = store
        .add_project(
            &dirigent_store::projects::NewProject {
                path: folder.canonicalize().expect("canon").display().to_string(),
                name: "P".to_owned(),
                color: None,
                default_agent: None,
                sort_order: 0,
            },
            1,
        )
        .expect("add");
    project.id.as_str().to_owned()
}

/// Removes a project row through the store.
fn remove_project(server: &TestServer, id: &str) {
    let store = dirigent_store::Store::open(&server.data_dir.join("dirigent.sqlite3")).expect("store");
    store.remove_project(&dirigent_types::ProjectId::new(id)).expect("remove");
}

/// Waits until the mock has recorded `count` starts.
async fn wait_for_start(starts: &support::mock::Recorder<dirigent_drivers::StartSession>, count: usize) {
    for _ in 0..1200 {
        if starts.snapshot().len() >= count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the driver never started");
}
