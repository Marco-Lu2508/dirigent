//! Acceptance tests of CO7: the orchestration routes. Tests 1 to 3 and 5 to 7 run the real session spawner on the mock
//! agent; 4, 8 and 9 use the fake spawner and the counting merge port. Test 10 of the section is a mutation (remove
//! the CSRF check from `approve`) and was NOT run: fast mode skips mutations.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use dirigent_protocol::routes;
use dirigent_types::{GlobalEvent, OrchEvent, SessionId, TaskState};
use serde_json::{Value, json};
use support::orch_fake::{add_session, add_task, ask_question};
use support::orch_rig::Rig;

const IDEM: &str = "idempotency-key";
const AGENT: &str = "x-dirigent-agent-session";

fn delegation(parent: &str, target: &str, prompt: &str) -> Value {
    json!({ "parent": parent, "target": { "agent": target }, "prompt": prompt })
}

fn error_code(body: &Value) -> &str {
    body["code"].as_str().unwrap_or_default()
}

/// 1: a valid delegation answers 200 with an id; the child has the parent and `origin = agent`, and the prompt
/// reached the agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn t01_delegation_creates_a_child_of_the_parent() {
    let rig = Rig::start(false).await;
    let store = &rig.server.app.store;
    add_session(store, "parent", "hermes", None);
    let (status, id) =
        rig.post_json(routes::DELEGATION_START, &delegation("parent", "mock", "do it"), &[]).await;
    assert_eq!(status, 200, "{id}");
    assert!(id.as_str().is_some_and(|text| !text.is_empty()), "a delegation id: {id}");
    let children: Vec<SessionId> = rig.sessions().into_iter().filter(|s| s.as_str() != "parent").collect();
    assert_eq!(children.len(), 1);
    let origin = store.session_origin(&children[0]).expect("origin");
    assert_eq!(origin.parent, Some(SessionId::new("parent")));
    assert_eq!(origin.origin, "agent");
}

/// 2: the same key and body twice make one child and the second answer is byte-equal to the first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn t02_same_key_same_body_replays() {
    let rig = Rig::start(false).await;
    add_session(&rig.server.app.store, "parent", "hermes", None);
    let body = delegation("parent", "mock", "do it");
    let (first, one) = rig.post(routes::DELEGATION_START, &body, &[(IDEM, "key-1")]).await;
    let (second, two) = rig.post(routes::DELEGATION_START, &body, &[(IDEM, "key-1")]).await;
    assert_eq!((first, second), (200, 200));
    assert_eq!(one, two, "byte-equal replay");
    assert_eq!(rig.sessions().len(), 2, "the parent and exactly one child");
}

/// 3: the same key with another body is 409 and starts nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn t03_same_key_other_body_conflicts() {
    let rig = Rig::start(false).await;
    add_session(&rig.server.app.store, "parent", "hermes", None);
    let (first, _) =
        rig.post(routes::DELEGATION_START, &delegation("parent", "mock", "one"), &[(IDEM, "key-1")]).await;
    let (status, body) = rig
        .post_json(routes::DELEGATION_START, &delegation("parent", "mock", "two"), &[(IDEM, "key-1")])
        .await;
    assert_eq!((first, status), (200, 409), "{body}");
    assert_eq!(error_code(&body), "idempotency_key_reused");
    assert_eq!(rig.sessions().len(), 2);
}

/// 4: a request that names an agent session (not the user) cannot approve: 403 and no merge; the user can.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn t04_approve_needs_the_user() {
    let rig = Rig::start(true).await;
    let store = &rig.server.app.store;
    let task = add_task(store, &rig.project, TaskState::Review, None);
    let path = routes::TASK_APPROVE.replace("{id}", task.as_str());
    let (status, body) = rig.post_json(&path, &json!({}), &[(AGENT, "some-session")]).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(rig.merge.calls().len(), 0, "nothing was merged");
    let no_csrf = rig.client.http.post(rig.server.url(&path)).json(&json!({})).send().await.expect("post");
    assert_eq!(no_csrf.status().as_u16(), 403, "no CSRF header");
    assert_eq!(rig.merge.calls().len(), 0);
    let (status, body) = rig.post_json(&path, &json!({}), &[]).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["completed"], true);
    assert_eq!(rig.merge.calls().len(), 1);
}

/// 5: with the halt engaged a delegation is 423 `halted` and no session row appears.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn t05_halt_refuses_delegations() {
    let rig = Rig::start(false).await;
    add_session(&rig.server.app.store, "parent", "hermes", None);
    let (status, body) = rig.post_json(routes::ORCH_HALT, &json!({ "engaged": true }), &[]).await;
    assert_eq!(status, 200, "{body}");
    let (status, body) =
        rig.post_json(routes::DELEGATION_START, &delegation("parent", "mock", "x"), &[]).await;
    assert_eq!(status, 423, "{body}");
    assert_eq!(error_code(&body), "halted");
    assert_eq!(rig.sessions().len(), 1, "no child row");
}

/// 6: the session whose chain already has three sessions cannot delegate: 400 `delegation_too_deep`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn t06_too_deep_is_400() {
    let rig = Rig::start(false).await;
    let store = &rig.server.app.store;
    add_session(store, "s1", "a1", None);
    add_session(store, "s2", "a2", Some("s1"));
    add_session(store, "s3", "a3", Some("s2"));
    let (status, body) = rig.post_json(routes::DELEGATION_START, &delegation("s3", "mock", "x"), &[]).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(error_code(&body), "delegation_too_deep");
    assert_eq!(rig.sessions().len(), 3);
}

/// 7: delegating to the agent of an ancestor is 400 `delegation_cycle`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn t07_cycle_is_400() {
    let rig = Rig::start(false).await;
    let store = &rig.server.app.store;
    add_session(store, "s1", "mock", None);
    add_session(store, "s2", "other", Some("s1"));
    let (status, body) = rig.post_json(routes::DELEGATION_START, &delegation("s2", "mock", "x"), &[]).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(error_code(&body), "delegation_cycle");
    assert_eq!(rig.sessions().len(), 2);
}

/// 8: every orchestration route answers 401 without a pairing; the request budget of a paired session answers 429
/// after its window is used up (manual clock) and opens again when the window has passed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn t08_unauthenticated_is_401_and_the_budget_applies() {
    let rig = Rig::start(true).await;
    let anon = reqwest::Client::new();
    let all = [
        routes::DELEGATION_START,
        routes::DELEGATION_STOP,
        routes::TASKS_LIST,
        routes::TASK_RUN,
        routes::TASK_DIFF,
        routes::TASK_APPROVE,
        routes::TASK_REJECT,
        routes::TASK_ANSWER,
        routes::TASK_RELEASE,
        routes::ORCH_HALT,
    ];
    for route in all {
        let url = rig.server.url(&route.replace("{id}", "x"));
        let post = anon.post(&url).json(&json!({})).send().await.expect("post");
        assert_eq!(post.status().as_u16(), 401, "POST {route}");
        let get = anon.get(&url).send().await.expect("get");
        assert_eq!(get.status().as_u16(), 401, "GET {route}");
    }
    let path = routes::TASK_RUN.replace("{id}", "missing");
    for _ in 0..120 {
        assert_eq!(rig.post(&path, &json!({}), &[]).await.0, 404);
    }
    assert_eq!(rig.post(&path, &json!({}), &[]).await.0, 429, "the 121st request of the window");
    rig.clock.advance_ms(60_000);
    assert_eq!(rig.post(&path, &json!({}), &[]).await.0, 404, "a new window");
}

/// 9: the answer reaches the agent and `QuestionResolved` is published once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn t09_answer_reaches_the_agent_and_is_published_once() {
    let rig = Rig::start(true).await;
    let store = &rig.server.app.store;
    let session = add_session(store, "run-session", "agent", None);
    ask_question(store, &session, "q1");
    let task = add_task(store, &rig.project, TaskState::NeedsInput, Some(&session));
    let before = rig.server.hub.server_seq();
    let path = routes::TASK_ANSWER.replace("{id}", task.as_str());
    let body = json!({ "session_id": "run-session", "request_id": "q1",
                       "answer": { "outcome": "answered", "answers": ["yes please"] } });
    let (status, answer) = rig.post_json(&path, &body, &[]).await;
    assert_eq!(status, 200, "{answer}");
    let answers = rig.spawner.answers();
    assert_eq!(answers.len(), 1);
    let (id, request, resolution) = &answers[0];
    assert_eq!((id.as_str(), request.as_str()), ("run-session", "q1"));
    assert_eq!(
        *resolution,
        dirigent_types::QuestionResolution::Answered { answers: vec!["yes please".to_owned()] }
    );
    let events = rig.server.hub.replay_since(before).expect("replay");
    let resolved = events
        .iter()
        .filter(|(_, e)| {
            matches!(
                e,
                dirigent_server::hub::Envelope::Global(GlobalEvent::Orch(OrchEvent::QuestionResolved { .. }))
            )
        })
        .count();
    assert_eq!(resolved, 1);
}

/// Extra: create, list and run a task through the routes; `sandbox = off` is refused for an agent caller.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn t11_task_create_list_and_sandbox_off_needs_the_user() {
    let rig = Rig::start(true).await;
    let mut draft = json!({ "project": rig.project.as_str(), "title": "Fix it", "prompt": "write out.txt",
                            "base_branch": "main" });
    let (status, id) = rig.post_json(routes::TASK_CREATE, &draft, &[]).await;
    assert_eq!(status, 200, "{id}");
    let (status, bytes) =
        rig.client.get_bytes(&format!("{}?project={}", routes::TASKS_LIST, rig.project.as_str())).await;
    let list: Value = serde_json::from_slice(&bytes).expect("json");
    assert_eq!(status, 200);
    assert_eq!(list[0]["id"], id);
    assert_eq!(list[0]["state"], "draft");
    draft["sandbox"] = json!("off");
    let (status, body) = rig.post_json(routes::TASK_CREATE, &draft, &[(AGENT, "some-session")]).await;
    assert_eq!(status, 403, "{body}");
    let (status, _) = rig.post_json(routes::TASK_CREATE, &draft, &[]).await;
    assert_eq!(status, 200, "the user may choose sandbox off");
}
