//! REL1: `POST /api/v1/tasks/{id}/release` (the user re-queues a task the global halt stopped). Each test drives the real
//! router with the fake spawner; the audit rows are read from the database like `World::audit_of` does.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use dirigent_protocol::routes;
use dirigent_types::TaskState;
use serde_json::{Value, json};
use support::orch_fake::add_task;
use support::orch_rig::Rig;

const IDEM: &str = "idempotency-key";
const AGENT: &str = "x-dirigent-agent-session";

fn release_path(task: &str) -> String {
    routes::TASK_RELEASE.replace("{id}", task)
}

fn audit_actions(rig: &Rig, subject: &str) -> Vec<String> {
    let conn = rusqlite::Connection::open(rig.server.app.config.database_path()).expect("raw connection");
    let mut stmt =
        conn.prepare("SELECT action FROM orch_audit WHERE subject_id = ?1 ORDER BY seq").expect("prepare");
    stmt.query_map([subject], |row| row.get::<_, String>(0))
        .expect("query")
        .map(|row| row.expect("row"))
        .collect()
}

async fn engage_halt(rig: &Rig, engaged: bool) {
    let (status, body) = rig.post_json(routes::ORCH_HALT, &json!({ "engaged": engaged }), &[]).await;
    assert_eq!(status, 200, "{body}");
}

/// 1: a halted task, after the halt is released, is re-queued by the route (204); the state is `queued` and the audit
/// row is `released`. Nothing is started by the release.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn release_after_the_halt_was_released_requeues_the_task() {
    let rig = Rig::start(true).await;
    let task = add_task(&rig.server.app.store, &rig.project, TaskState::Halted, None);
    engage_halt(&rig, true).await;
    engage_halt(&rig, false).await;
    let (status, body) = rig.post(&release_path(task.as_str()), &json!({}), &[]).await;
    assert_eq!(status, 204, "{}", String::from_utf8_lossy(&body));
    let row = rig.server.app.store.orch().task_row(&task).expect("read").expect("task");
    assert_eq!(row.state, TaskState::Queued);
    assert_eq!(audit_actions(&rig, task.as_str()), vec!["created".to_owned(), "released".to_owned()]);
}

/// 2: while the halt is engaged the release is `423 halted` and the task stays `halted`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn release_while_the_halt_is_engaged_is_423() {
    let rig = Rig::start(true).await;
    let task = add_task(&rig.server.app.store, &rig.project, TaskState::Halted, None);
    engage_halt(&rig, true).await;
    let (status, body) = rig.post_json(&release_path(task.as_str()), &json!({}), &[]).await;
    assert_eq!(status, 423, "{body}");
    assert_eq!(body["code"], "halted");
    let row = rig.server.app.store.orch().task_row(&task).expect("read").expect("task");
    assert_eq!(row.state, TaskState::Halted);
    assert_eq!(
        audit_actions(&rig, task.as_str()),
        vec!["created".to_owned()],
        "no audit row for a refused release"
    );
}

/// 3: a running and a review task are refused with 409 and keep their state.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn release_of_a_running_or_review_task_is_409() {
    let rig = Rig::start(true).await;
    for state in [TaskState::Running, TaskState::Review] {
        let task = add_task(&rig.server.app.store, &rig.project, state, None);
        let (status, body) = rig.post_json(&release_path(task.as_str()), &json!({}), &[]).await;
        assert_eq!(status, 409, "{body}");
        let row = rig.server.app.store.orch().task_row(&task).expect("read").expect("task");
        assert_eq!(row.state, state);
    }
}

/// 4: an agent-session header is 403, an unpaired request is 401, and a POST without the CSRF header is 403; none of
/// them changes the task.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn release_needs_the_user_a_pairing_and_csrf() {
    let rig = Rig::start(true).await;
    let task = add_task(&rig.server.app.store, &rig.project, TaskState::Halted, None);
    let path = release_path(task.as_str());
    let (status, body) = rig.post_json(&path, &json!({}), &[(AGENT, "some-session")]).await;
    assert_eq!(status, 403, "{body}");
    let anon =
        reqwest::Client::new().post(rig.server.url(&path)).json(&json!({})).send().await.expect("post");
    assert_eq!(anon.status().as_u16(), 401);
    let no_csrf = rig.client.http.post(rig.server.url(&path)).json(&json!({})).send().await.expect("post");
    assert_eq!(no_csrf.status().as_u16(), 403);
    let row = rig.server.app.store.orch().task_row(&task).expect("read").expect("task");
    assert_eq!(row.state, TaskState::Halted);
    assert_eq!(
        audit_actions(&rig, task.as_str()),
        vec!["created".to_owned()],
        "no audit row for a refused release"
    );
}

/// 5: an unknown task is 404.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn release_of_an_unknown_task_is_404() {
    let rig = Rig::start(true).await;
    let (status, body) = rig.post_json(&release_path("missing"), &json!({}), &[]).await;
    assert_eq!(status, 404, "{body}");
}

/// 6: a replayed Idempotency-Key answers the stored 204 (marked as replayed) and does not release twice: the second
/// plain release would be 409, so the replay is what answers 204.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replayed_idempotency_key_answers_the_stored_reply() {
    let rig = Rig::start(true).await;
    let task = add_task(&rig.server.app.store, &rig.project, TaskState::Halted, None);
    let path = release_path(task.as_str());
    let (first, one) = rig.post(&path, &json!({}), &[(IDEM, "rel-key-1")]).await;
    let (second, two) = rig.post(&path, &json!({}), &[(IDEM, "rel-key-1")]).await;
    assert_eq!((first, second), (204, 204));
    assert_eq!(one, two, "byte-equal replay");
    assert_eq!(
        audit_actions(&rig, task.as_str()),
        vec!["created".to_owned(), "released".to_owned()],
        "one release"
    );
    let (plain, body) = rig.post_json(&path, &json!({}), &[]).await;
    assert_eq!(plain, 409, "{body}");
    assert_eq!(body["code"], Value::from("invalid_transition"));
}
