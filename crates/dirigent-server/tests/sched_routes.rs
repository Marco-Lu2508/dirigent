//! Acceptance tests of CS15: the automation, schedule, cron preview and personal agent routes, with the CSRF, pairing
//! and project-root rules, and the scheduler's stop on the server state.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod support;

use std::time::Duration;

use dirigent_protocol::routes;
use dirigent_types::{AgentBinding, AutomationDraft};
use serde_json::{Value, json};
use support::{Client, TestOptions, TestServer};

/// Starts a server whose only project root is a fresh temporary folder. Returns the server, the paired client, the
/// canonical root path and the temporary directory that must stay alive.
async fn setup() -> (TestServer, Client, String, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tmp");
    let root = std::fs::canonicalize(dir.path()).expect("canonical").to_str().expect("utf8").to_owned();
    let settings = json!({ "general": { "project_roots": [root.clone()] } });
    let server =
        TestServer::start_with(TestOptions { settings: Some(settings), ..TestOptions::default() }).await;
    let client = Client::pair(&server).await;
    (server, client, root, dir)
}

/// A valid automation draft as JSON, serialized from the shared type so the field names are the real ones.
fn draft(name: &str, cwd: &str, cron: Option<&str>, enabled: bool) -> Value {
    serde_json::to_value(AutomationDraft {
        id: None,
        name: name.to_owned(),
        prompt: "Check the build.".to_owned(),
        agent: AgentBinding::default(),
        cwd: cwd.to_owned(),
        zone: "Europe/Berlin".to_owned(),
        cron: cron.map(str::to_owned),
        enabled,
    })
    .expect("draft json")
}

/// GET with the session cookie; answers the status and the parsed body.
async fn get(client: &Client, path: &str) -> (u16, Value) {
    let (status, bytes) = client.get_bytes(path).await;
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// DELETE with the cookie and, when `csrf` is set, the CSRF header.
async fn delete(client: &Client, path: &str, csrf: bool) -> u16 {
    let mut request = client.http.delete(format!("{}{path}", client.base));
    if csrf {
        request = request.header(dirigent_protocol::CSRF_HEADER, &client.csrf);
    }
    request.send().await.expect("delete").status().as_u16()
}

/// Test 1: create, list, get, update and delete round trip; the schedules list shows the automation as its source.
#[tokio::test]
async fn t01_create_list_get_update_delete_round_trip() {
    let (_server, client, root, _dir) = setup().await;
    let (status, created) =
        client.post_json(routes::AUTOMATIONS, &draft("Nightly", &root, Some("30 2 * * *"), true)).await;
    assert_eq!(status, 200, "{created}");
    let id = created["id"].as_str().expect("id").to_owned();
    assert_eq!(created["cwd"], root);

    let (_, list) = get(&client, routes::AUTOMATIONS).await;
    assert_eq!(list["items"].as_array().map(Vec::len), Some(1));

    let (status, one) = get(&client, &routes::AUTOMATION.replace("{id}", &id)).await;
    assert_eq!(status, 200);
    assert_eq!(one["name"], "Nightly");

    let (_, schedules) = get(&client, routes::SCHEDULES).await;
    let rows = schedules["rows"].as_array().expect("rows");
    assert!(rows.iter().any(|row| row["source"] == "automation" && row["id"] == id.as_str()));

    let mut changed = draft("Nightly 2", &root, Some("30 2 * * *"), true);
    changed["id"] = json!(id);
    let (status, updated) = client.post_json(routes::AUTOMATIONS, &changed).await;
    assert_eq!(status, 200);
    assert_eq!(updated["name"], "Nightly 2");

    assert_eq!(delete(&client, &routes::AUTOMATION.replace("{id}", &id), true).await, 204);
    let (status, _) = get(&client, &routes::AUTOMATION.replace("{id}", &id)).await;
    assert_eq!(status, 404);
}

/// Test 2: a `cwd` that is a symlink inside the root and points outside it is a 400 and nothing is stored.
#[tokio::test]
async fn t02_symlink_pointing_outside_the_root_is_400() {
    let (_server, client, root, _dir) = setup().await;
    let outside = tempfile::tempdir().expect("outside");
    let link = format!("{root}/escape");
    std::os::unix::fs::symlink(outside.path(), &link).expect("symlink");
    let (status, body) = client.post_json(routes::AUTOMATIONS, &draft("Escape", &link, None, true)).await;
    assert_eq!(status, 400, "{body}");
    let (_, list) = get(&client, routes::AUTOMATIONS).await;
    assert_eq!(list["items"].as_array().map(Vec::len), Some(0));
}

/// Test 8 (cwd outside the root, not a symlink): a folder that is not under any root is a 400.
#[tokio::test]
async fn t08_cwd_outside_the_root_is_400() {
    let (_server, client, _root, _dir) = setup().await;
    let outside = tempfile::tempdir().expect("outside");
    let path = std::fs::canonicalize(outside.path()).expect("canonical").to_str().expect("utf8").to_owned();
    let (status, _) = client.post_json(routes::AUTOMATIONS, &draft("Outside", &path, None, true)).await;
    assert_eq!(status, 400);
}

/// Test 3: a write without the CSRF header is refused with 403.
#[tokio::test]
async fn t03_missing_csrf_is_403() {
    let (server, client, root, _dir) = setup().await;
    let resp = client
        .http
        .post(server.url(routes::AUTOMATIONS))
        .json(&draft("NoCsrf", &root, None, true))
        .send()
        .await
        .expect("post");
    assert_eq!(resp.status().as_u16(), 403);
}

/// Test 4: the preview returns five instants, the first at the next 02:30 Berlin time (01:30 UTC in winter); a
/// four-field expression is a 400.
#[tokio::test]
async fn t04_preview_returns_bounded_instants_and_refuses_bad_cron() {
    let (_server, client, _root, _dir) = setup().await;
    let (status, body) = get(
        &client,
        &format!("{}?expr=30%202%20*%20*%20*&zone=Europe/Berlin&count=5", routes::AUTOMATION_PREVIEW),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let instants = body["instants"].as_array().expect("instants");
    assert_eq!(instants.len(), 5);
    assert!(instants[0].as_str().expect("text").ends_with("T01:30:00+00:00"), "{instants:?}");

    let (status, _) = get(
        &client,
        &format!("{}?expr=0%200%20*%20*&zone=Europe/Berlin&count=2", routes::AUTOMATION_PREVIEW),
    )
    .await;
    assert_eq!(status, 400);
}

/// Test 6 (personal hand-off): a body that names a target other than `conversation` is a 400.
#[tokio::test]
async fn t06_handoff_with_another_target_is_400() {
    let (_server, client, _root, _dir) = setup().await;
    let (status, _) = client
        .post_json(
            routes::PERSONAL_HANDOFF,
            &json!({ "agentId": "mock", "target": { "kind": "task", "title": "x" } }),
        )
        .await;
    assert_eq!(status, 400);
}

/// Test 7: an anonymous GET of an automation route gets the same status as an anonymous POST of an existing route.
#[tokio::test]
async fn t07_unpaired_requests_match_the_other_routes_status() {
    let (server, _client, _root, _dir) = setup().await;
    let anon = reqwest::Client::new();
    let ours = anon.get(server.url(routes::AUTOMATIONS)).send().await.expect("get").status().as_u16();
    let existing =
        anon.post(server.url(routes::LIST_AGENTS)).json(&json!({})).send().await.expect("post").status();
    assert_eq!(ours, 401);
    assert_eq!(ours, existing.as_u16());
}

/// Pause, resume, and run-now on a paused automation (refused with 409 while it is paused).
#[tokio::test]
async fn t05_pause_resume_and_run_refused_while_paused() {
    let (_server, client, root, _dir) = setup().await;
    let (_, created) =
        client.post_json(routes::AUTOMATIONS, &draft("Pausable", &root, Some("0 9 * * *"), true)).await;
    let id = created["id"].as_str().expect("id").to_owned();

    let (status, paused) = client.post_json(&routes::AUTOMATION_PAUSE.replace("{id}", &id), &json!({})).await;
    assert_eq!(status, 200);
    assert_eq!(paused["enabled"], false);
    assert!(paused["nextRunUtc"].is_null());

    let (status, refused) = client.post_json(&routes::AUTOMATION_RUN.replace("{id}", &id), &json!({})).await;
    assert_eq!(status, 409, "{refused}");

    let (status, resumed) =
        client.post_json(&routes::AUTOMATION_RESUME.replace("{id}", &id), &json!({})).await;
    assert_eq!(status, 200);
    assert_eq!(resumed["enabled"], true);
    assert!(resumed["nextRunUtc"].is_string());
}

/// An invalid cron expression is a 400 with the `bad_request` code; a duplicate name is a 409 with `conflict`.
#[tokio::test]
async fn t06b_invalid_cron_is_400_and_duplicate_name_is_409() {
    let (_server, client, root, _dir) = setup().await;
    let (status, body) =
        client.post_json(routes::AUTOMATIONS, &draft("BadCron", &root, Some("0 0 * *"), true)).await;
    assert_eq!(status, 400);
    assert_eq!(body["code"], "bad_request");

    let (status, _) = client.post_json(routes::AUTOMATIONS, &draft("Same", &root, None, true)).await;
    assert_eq!(status, 200);
    let (status, body) = client.post_json(routes::AUTOMATIONS, &draft("Same", &root, None, true)).await;
    assert_eq!(status, 409);
    assert_eq!(body["code"], "conflict");
}

/// Personal agents: create, list, and the hand-off of any target other than `conversation` is refused (already in
/// test 6 for the body shape); here the list shows the created agent.
#[tokio::test]
async fn t10_personal_create_and_list() {
    let (_server, client, _root, _dir) = setup().await;
    let body = json!({
        "name": "Helper",
        "persona": "Calm and brief.",
        "rules": "Ask before writing files.",
        "brain": { "agentId": "mock", "profile": null }
    });
    let (status, created) = client.post_json(routes::PERSONAL_CREATE, &body).await;
    assert_eq!(status, 200, "{created}");
    let id = created["id"].as_str().expect("id").to_owned();
    let (status, list) = get(&client, routes::PERSONAL).await;
    assert_eq!(status, 200);
    assert!(list["agents"].as_array().expect("agents").iter().any(|a| a["id"] == id.as_str()));
}

/// The scheduler on the server state: `stop` is awaited and returns, and a second `stop` is harmless.
#[tokio::test]
async fn t11_scheduler_stop_returns_and_leaves_nothing_running() {
    let (server, _client, _root, _dir) = setup().await;
    let sched = server.app.sched.clone().expect("scheduler opened");
    sched.start();
    tokio::time::timeout(Duration::from_secs(5), sched.stop()).await.expect("stop returns");
    tokio::time::timeout(Duration::from_secs(5), sched.stop()).await.expect("second stop returns");
}
