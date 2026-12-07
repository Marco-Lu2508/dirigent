//! CO7, forge gap: a task made from a forge item (`FORGE_TO_TASK`) has a prompt built from the item, so it can be run
//! through the orchestration route (fake spawner, real git worktree). The item text is data inside a fixed template.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use dirigent_git::testkit::FixtureRepo;
use dirigent_protocol::routes;
use dirigent_types::{ForgeId, TaskId, TaskState};
use serde_json::json;
use support::forge_stub::{Canned, Stub};
use support::orch_fake::add_project;
use support::orch_rig::Rig;

/// A title with markup, a shell fragment and a control character; it must reach the agent only as data.
const HOSTILE: &str = "Fix <b>it</b>; rm -rf / $(id)\u{1b}[31m";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_forge_task_runs_with_the_prompt_built_from_the_item() {
    let item = json!({
        "number": 7, "title": HOSTILE, "state": "open", "user": { "login": "ada" },
        "updated_at": "2026-01-01T00:00:00Z", "html_url": "https://example.org/octo/repo/issues/7", "labels": [],
    });
    let stub = Stub::start(vec![("7", vec![Canned::new(200, &[], &item.to_string())])]).await;
    let rig = Rig::start(true).await;
    let repo = FixtureRepo::new();
    repo.write_bytes("a.txt", b"one");
    let _ = repo.git(&["add", "a.txt"]);
    let _ = repo.git(&["commit", "-q", "-m", "first"]);
    let project = add_project(&rig.server.app.store, repo.root());

    let cfg = json!({ "id": "gh", "kind": "git_hub", "base_url": format!("http://{}/", stub.addr()),
        "allow_private_hosts": [], "allow_insecure_loopback": true, "max_pages": 1, "has_token": false });
    let (status, body) = rig.client.post_json(routes::FORGE_ADD, &json!({ "forge": cfg })).await;
    assert_eq!(status, 200, "{body}");
    let to_task = json!({
        "item": { "forge": "gh", "owner": "octo", "repo": "repo", "kind": "issue", "number": 7 },
        "project_id": project.as_str(),
    });
    let (status, made) = rig.client.post_json(routes::FORGE_TO_TASK, &to_task).await;
    assert_eq!(status, 200, "{made}");
    let task = TaskId::new(made["task_id"].as_str().expect("task id"));
    let row = rig.server.app.store.orch().task_row(&task).expect("row").expect("task");
    assert!(row.prompt.contains("--- BEGIN ITEM TEXT ---") && row.prompt.len() <= 8 * 1024);
    assert!(!row.prompt.chars().any(|c| c.is_control() && c != '\n'), "control characters are stripped");

    let path = routes::TASK_RUN.replace("{id}", task.as_str());
    let (status, run) = rig.post_json(&path, &json!({}), &[]).await;
    assert_eq!(status, 200, "{run}");
    let spawns = rig.spawner.spawns();
    assert_eq!(spawns.len(), 1);
    assert_eq!(spawns[0].prompt, row.prompt, "the agent gets the stored prompt");
    assert!(spawns[0].prompt.contains("Title: Fix <b>it</b>; rm -rf / $(id)[31m"));
    let state = rig.server.app.store.orch().task_row(&task).expect("row").expect("task").state;
    assert_eq!(state, TaskState::Running);
    let _ = ForgeId::parse("gh").expect("id");
}
