//! Acceptance tests of PI14: a forge item becomes a draft task (`FORGE_TO_TASK`), and the opt-in auto-pickup of labelled
//! issues after a poll. The forge is a canned stub on 127.0.0.1 and the poll clock is [`SimClock`]; no test reads
//! wall-clock time or reaches the network.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use std::sync::Arc;

use dirigent_forge::clock::Clock;
use dirigent_protocol::routes;
use dirigent_store::orch::{task_by_source, task_count, task_source, task_state, task_title};
use dirigent_types::{ForgeId, ForgeItemKind, TaskId, TaskState};
use serde_json::{Value, json};
use support::forge_stub::{Canned, Stub};
use support::sim_clock::{SimClock, run_to, secs, wait_until};
use support::{Client, TestOptions, TestServer};

/// Id of the forge every test adds.
const FORGE: &str = "gh";
/// A title with shell metacharacters, a newline and a path traversal. It must be stored verbatim.
const HOSTILE: &str = "x'; rm -rf / ; $(id) `id` | cat\n../../etc/passwd && echo pwned";

/// One GitHub issue as the stub sends it, with the given label names.
fn issue(number: u64, title: &str, labels: &[&str]) -> Value {
    json!({
        "number": number,
        "title": title,
        "state": "open",
        "user": { "login": "ada" },
        "updated_at": "2026-01-01T00:00:00Z",
        "html_url": format!("https://example.org/octo/repo/issues/{number}"),
        "labels": labels.iter().map(|name| json!({ "name": name })).collect::<Vec<_>>(),
    })
}

/// A poll answer of the issues endpoint holding the given issues.
fn list(items: &[Value]) -> Canned {
    Canned::new(200, &[], &Value::Array(items.to_vec()).to_string())
}

/// A server, a logged-in client, a stub forge, a simulated clock and one project. The rule, when given, is
/// `(label, enabled)` on the forge's issues. The first poll task has parked on its first wait when this returns.
struct Scene {
    server: TestServer,
    client: Client,
    sim: Arc<SimClock>,
    stub: Stub,
    project: String,
    _folder: tempfile::TempDir,
}

async fn start(issues: Vec<Canned>, rule: Option<(&str, bool)>, interval: u64) -> Scene {
    let stub = Stub::start(vec![
        ("issues", issues),
        ("pulls", vec![Canned::new(200, &[], "[]")]),
        ("7", vec![Canned::new(200, &[], &issue(7, "Seven", &[]).to_string())]),
    ])
    .await;
    let sim = SimClock::new();
    let server = TestServer::start_with(TestOptions {
        settings: Some(json!({ "forge": { "poll_interval_secs": interval } })),
        ..TestOptions::default()
    })
    .await;
    let clock: Arc<dyn Clock> = sim.clone();
    server.app.forge.set_clock(clock);
    let client = Client::pair(&server).await;

    let folder = tempfile::tempdir().expect("tmp");
    let path = folder.path().join("repo");
    std::fs::create_dir_all(&path).expect("folder");
    let (status, body) =
        client.post_json(routes::PROJECT_ADD, &json!({ "path": path.to_str().unwrap() })).await;
    assert_eq!(status, 200, "add project: {body}");
    let project = body["id"].as_str().expect("id").to_owned();

    if let Some((label, enabled)) = rule {
        let rule = json!({ "forge": FORGE, "project": project, "label": label, "enabled": enabled });
        server.app.settings.update(&json!({ "forge": { "pickup": [rule] } })).expect("pickup rule");
    }

    let cfg = json!({
        "id": FORGE,
        "kind": "git_hub",
        "base_url": format!("http://{}/", stub.addr()),
        "allow_private_hosts": [],
        "allow_insecure_loopback": true,
        "max_pages": 1,
        "has_token": false
    });
    let (status, body) = client.post_json(routes::FORGE_ADD, &json!({ "forge": cfg })).await;
    assert_eq!(status, 200, "adding the forge must succeed: {body}");
    server.app.forge.watch_repo(&ForgeId::parse(FORGE).unwrap(), "octo", "repo");
    wait_until("the poll task to park on its first wait", || sim.pending_count() >= 1).await;
    Scene { server, client, sim, stub, project, _folder: folder }
}

/// The body of `FORGE_TO_TASK` for issue 7 of the stub, in the given project.
fn to_task_body(project: &str) -> Value {
    json!({
        "item": { "forge": FORGE, "owner": "octo", "repo": "repo", "kind": "issue", "number": 7 },
        "project_id": project
    })
}

/// Test 1: `FORGE_TO_TASK` creates one task of the item; the same item again returns that task, not a second one.
#[tokio::test]
async fn t1_to_task_creates_one_task_and_returns_it_again() {
    let s = start(vec![list(&[])], None, 60).await;
    let (status, first) = s.client.post_json(routes::FORGE_TO_TASK, &to_task_body(&s.project)).await;
    assert_eq!(status, 200, "{first}");
    let (status, second) = s.client.post_json(routes::FORGE_TO_TASK, &to_task_body(&s.project)).await;
    assert_eq!(status, 200, "{second}");
    assert_eq!(first["task_id"], second["task_id"], "the second call returns the existing task");

    let store = &s.server.app.store;
    assert_eq!(task_count(store).unwrap(), 1, "exactly one task");
    let id = TaskId::new(first["task_id"].as_str().expect("task id"));
    let source = task_source(store, &id).unwrap().expect("source");
    assert_eq!(source.forge.as_str(), FORGE);
    assert_eq!(source.number, 7);
    assert_eq!(source.url, "https://example.org/octo/repo/issues/7", "the stub's html_url");
    assert_eq!(task_state(store, &id).unwrap(), Some(TaskState::Draft), "a made task starts in draft");
    s.server.app.forge.stop_all_polls().await;
}

/// Test 2: a project that does not exist is refused with the typed `not_found` error, and no task is written.
#[tokio::test]
async fn t2_unknown_project_is_refused_with_typed_error() {
    let s = start(vec![list(&[])], None, 60).await;
    let (status, body) = s.client.post_json(routes::FORGE_TO_TASK, &to_task_body("no-such-project")).await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(body["code"], "not_found", "typed error code: {body}");
    assert_eq!(task_count(&s.server.app.store).unwrap(), 0);
    s.server.app.forge.stop_all_polls().await;
}

/// Test 3: with no rule configured, a poll that sees a labelled issue creates no task (auto-pickup is off by default).
#[tokio::test]
async fn t3_auto_pickup_is_off_by_default() {
    let s = start(vec![list(&[issue(1, "Fix it", &["ready"])])], None, 60).await;
    run_to(&s.sim, secs(60)).await;
    wait_until("the issues poll", || s.stub.count_for("issues") == 1).await;
    wait_until("the poll to finish", || s.sim.pending_count() >= 1).await;
    assert_eq!(task_count(&s.server.app.store).unwrap(), 0, "no rule, no task");
    s.server.app.forge.stop_all_polls().await;
}

/// Test 3b: a rule that is switched off (`enabled: false`) creates no task either.
#[tokio::test]
async fn t3b_disabled_rule_creates_no_task() {
    let s = start(vec![list(&[issue(1, "Fix it", &["ready"])])], Some(("ready", false)), 60).await;
    run_to(&s.sim, secs(60)).await;
    wait_until("the issues poll", || s.stub.count_for("issues") == 1).await;
    wait_until("the poll to finish", || s.sim.pending_count() >= 1).await;
    assert_eq!(task_count(&s.server.app.store).unwrap(), 0, "a disabled rule picks up nothing");
    s.server.app.forge.stop_all_polls().await;
}

/// Test 4: a label that is not on the allow-list is ignored.
#[tokio::test]
async fn t4_label_off_the_allow_list_is_ignored() {
    let s = start(vec![list(&[issue(1, "Fix it", &["bug"])])], Some(("ready", true)), 60).await;
    run_to(&s.sim, secs(60)).await;
    wait_until("the issues poll", || s.stub.count_for("issues") == 1).await;
    wait_until("the poll to finish", || s.sim.pending_count() >= 1).await;
    assert_eq!(task_count(&s.server.app.store).unwrap(), 0, "only the rule's label picks up");
    s.server.app.forge.stop_all_polls().await;
}

/// Test 5: a labelled issue is picked up once across two polls, and the task is a draft, never approved.
#[tokio::test]
async fn t5_labelled_issue_is_picked_up_exactly_once_across_polls() {
    let s = start(vec![list(&[issue(1, "Fix it", &["ready"])])], Some(("ready", true)), 60).await;
    run_to(&s.sim, secs(60)).await;
    wait_until("the first poll", || s.stub.count_for("issues") == 1).await;
    wait_until("one task", || task_count(&s.server.app.store).unwrap() == 1).await;
    run_to(&s.sim, secs(120)).await;
    wait_until("the second poll", || s.stub.count_for("issues") == 2).await;
    wait_until("the second poll to finish", || s.sim.pending_count() >= 1).await;
    let store = &s.server.app.store;
    assert_eq!(task_count(store).unwrap(), 1, "the dedupe key holds across polls");
    let forge = ForgeId::parse(FORGE).unwrap();
    let id = task_by_source(store, &forge, ForgeItemKind::Issue, 1).unwrap().expect("the picked task");
    assert_eq!(task_state(store, &id).unwrap(), Some(TaskState::Draft), "auto-picked tasks are not approved");
    assert_eq!(task_title(store, &id).unwrap().as_deref(), Some("Fix it"));
    s.server.app.forge.stop_all_polls().await;
}

/// Test 6: the hourly cap holds on the manual clock. Six labelled issues make five tasks in the first hour; the sixth
/// waits for the first slot to age out, one hour later.
#[tokio::test]
async fn t6_hourly_cap_holds_with_the_manual_clock() {
    let six: Vec<Value> = (1..=6).map(|n| issue(n, &format!("Task {n}"), &["ready"])).collect();
    let s = start(vec![list(&six)], Some(("ready", true)), 1800).await;
    let store = &s.server.app.store;
    run_to(&s.sim, secs(1800)).await;
    wait_until("the first poll", || s.stub.count_for("issues") == 1).await;
    wait_until("five tasks", || task_count(store).unwrap() == 5).await;
    run_to(&s.sim, secs(3600)).await;
    wait_until("the second poll", || s.stub.count_for("issues") == 2).await;
    wait_until("the second poll to finish", || s.sim.pending_count() >= 1).await;
    assert_eq!(task_count(store).unwrap(), 5, "the cap of five per hour holds");
    run_to(&s.sim, secs(5400)).await;
    wait_until("the third poll", || s.stub.count_for("issues") == 3).await;
    wait_until("the third poll to finish", || s.sim.pending_count() >= 1).await;
    assert_eq!(task_count(store).unwrap(), 6, "the sixth issue is picked once the first slot has aged out");
    s.server.app.forge.stop_all_polls().await;
}

/// Test 7: a hostile title is stored verbatim; it is only data, never a command or a path.
#[tokio::test]
async fn t7_hostile_title_is_stored_verbatim() {
    let s = start(vec![list(&[issue(9, HOSTILE, &["ready"])])], Some(("ready", true)), 60).await;
    run_to(&s.sim, secs(60)).await;
    wait_until("the issues poll", || s.stub.count_for("issues") == 1).await;
    wait_until("one task", || task_count(&s.server.app.store).unwrap() == 1).await;
    let store = &s.server.app.store;
    let forge = ForgeId::parse(FORGE).unwrap();
    let id = task_by_source(store, &forge, ForgeItemKind::Issue, 9).unwrap().expect("the picked task");
    assert_eq!(task_title(store, &id).unwrap().as_deref(), Some(HOSTILE), "the title is stored verbatim");
    assert_eq!(task_state(store, &id).unwrap(), Some(TaskState::Draft));
    s.server.app.forge.stop_all_polls().await;
}

/// Test 8: the pickup code never merges or comments; the check is a grep over the module source.
#[test]
fn t8_pickup_source_has_no_merge_or_comment_call() {
    let src = include_str!("../src/forge/pickup.rs");
    assert!(!src.contains("merge_pull"), "pickup.rs must not call merge_pull");
    assert!(!src.contains("create_comment"), "pickup.rs must not call create_comment");
}
