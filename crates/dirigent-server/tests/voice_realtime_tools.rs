//! PFM5: the closed tool set, the confirmation gate and the timeline entries of the companion.
#![allow(clippy::expect_used, clippy::unwrap_used, missing_docs)]

mod support;

use std::time::Duration;

use dirigent_store::orch::task_count;
use dirigent_store::projects::NewProject;
use dirigent_voice::realtime::ProviderEvent;
use serde_json::{Value, json};
use support::realtime::{Rt, Ws, poll, send, try_next, until};

/// Real time given to something that must NOT happen.
const QUIET: Duration = Duration::from_millis(400);

/// A started relay with one project, so `start_task` has somewhere to go.
async fn rig() -> (Rt, Ws) {
    let rt = Rt::start(true, true).await;
    let path = rt.server.data_dir.to_string_lossy().into_owned();
    let new = NewProject { path, name: "p".to_owned(), color: None, default_agent: None, sort_order: 0 };
    rt.server.app.store.add_project(&new, 0).expect("project");
    let ws = rt.open_ready().await;
    (rt, ws)
}

fn tasks(rt: &Rt) -> usize {
    task_count(&rt.server.app.store).expect("count")
}

/// The payloads of the `voice_tool` audit rows.
fn voice_rows(rt: &Rt) -> Vec<Value> {
    let conn = rusqlite::Connection::open(rt.server.app.config.database_path()).expect("db");
    let mut stmt =
        conn.prepare("SELECT payload_json FROM orch_audit WHERE action = 'voice_tool' ORDER BY seq").unwrap();
    let rows = stmt.query_map([], |row| row.get::<_, String>(0)).unwrap();
    rows.map(|row| serde_json::from_str(&row.unwrap()).unwrap()).collect()
}

fn start_task(id: &str) -> ProviderEvent {
    ProviderEvent::ToolCall {
        call_id: id.to_owned(),
        name: "start_task".to_owned(),
        args: json!({ "agent_id": "mock", "prompt": "write the docs" }),
    }
}

// 3: without a confirmation no task exists; after `confirm ok` exactly one does.
#[tokio::test]
async fn start_task_waits_for_the_confirmation() {
    let (rt, mut ws) = rig().await;
    rt.fake.push(start_task("c1"));
    let (ask, _) = until(&mut ws, "tool_call").await;
    assert_eq!((ask["call_id"].as_str(), ask["name"].as_str()), (Some("c1"), Some("start_task")));
    assert!(try_next(&mut ws, QUIET).await.is_none());
    assert_eq!(tasks(&rt), 0, "a task exists without the user's click");
    assert_eq!(rt.fake.results_received().len(), 0);
    send(&mut ws, &json!({ "type": "confirm", "call_id": "c1", "ok": true })).await;
    poll("the result at the provider", || rt.fake.results_received().len() == 1).await;
    assert_eq!(tasks(&rt), 1);
    let (id, output) = rt.fake.results_received().remove(0);
    assert_eq!(id, "c1");
    assert!(output["task_id"].is_string(), "{output}");
    // A second answer to the same call changes nothing.
    send(&mut ws, &json!({ "type": "confirm", "call_id": "c1", "ok": true })).await;
    let (error, _) = until(&mut ws, "error").await;
    assert_eq!(error["code"], "unknown_call");
    assert_eq!(tasks(&rt), 1);
}

// 4: a refusal creates nothing and tells the model.
#[tokio::test]
async fn a_refusal_creates_no_task() {
    let (rt, mut ws) = rig().await;
    rt.fake.push(start_task("c2"));
    until(&mut ws, "tool_call").await;
    send(&mut ws, &json!({ "type": "confirm", "call_id": "c2", "ok": false })).await;
    poll("the refusal at the provider", || rt.fake.results_received().len() == 1).await;
    assert_eq!(rt.fake.results_received()[0].1, json!({ "error": "refused" }));
    assert_eq!(tasks(&rt), 0);
    assert_eq!(voice_rows(&rt).len(), 0, "a refused call did not run, so it writes no entry");
}

// 5: a name outside the closed set gets `unknown_tool` and no side effect.
#[tokio::test]
async fn an_unknown_tool_is_refused_without_side_effects() {
    let (rt, mut ws) = rig().await;
    rt.fake.push(ProviderEvent::ToolCall {
        call_id: "x".into(),
        name: "delete_project".into(),
        args: json!({}),
    });
    let (error, _) = until(&mut ws, "error").await;
    assert_eq!(error["code"], "unknown_tool");
    poll("the error at the provider", || rt.fake.results_received().len() == 1).await;
    assert_eq!(rt.fake.results_received()[0].1, json!({ "error": "unknown_tool" }));
    assert_eq!((tasks(&rt), voice_rows(&rt).len()), (0, 0));
    assert!(try_next(&mut ws, QUIET).await.is_none(), "no frame asks the user about an unknown tool");
}

// A known tool with bad arguments is refused too.
#[tokio::test]
async fn bad_arguments_are_refused() {
    let (rt, mut ws) = rig().await;
    rt.fake.push(ProviderEvent::ToolCall { call_id: "b".into(), name: "start_task".into(), args: json!({}) });
    let (error, _) = until(&mut ws, "error").await;
    assert_eq!(error["code"], "bad_tool_args");
    assert_eq!(tasks(&rt), 0);
}

// 7: a `search_sessions` call writes one entry with `source = "voice"`.
#[tokio::test]
async fn a_search_writes_one_voice_timeline_entry() {
    let (rt, ws) = rig().await;
    assert_eq!(voice_rows(&rt).len(), 0);
    rt.fake.push(ProviderEvent::ToolCall {
        call_id: "s1".into(),
        name: "search_sessions".into(),
        args: json!({ "query": "login bug" }),
    });
    poll("the result at the provider", || rt.fake.results_received().len() == 1).await;
    assert_eq!(rt.fake.results_received()[0].1, json!({ "sessions": [] }));
    let rows = voice_rows(&rt);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0]["source"].as_str(), rows[0]["tool"].as_str()),
        (Some("voice"), Some("search_sessions"))
    );
    assert_eq!(rows[0]["outcome"], "ok");
    assert_eq!(tasks(&rt), 0);
    drop(ws);
}

// A confirmed `start_task` with an unknown agent runs nothing but is on the timeline with its outcome.
#[tokio::test]
async fn an_unknown_agent_creates_nothing() {
    let (rt, mut ws) = rig().await;
    rt.fake.push(ProviderEvent::ToolCall {
        call_id: "u".into(),
        name: "start_task".into(),
        args: json!({ "agent_id": "no-such-agent", "prompt": "x" }),
    });
    until(&mut ws, "tool_call").await;
    send(&mut ws, &json!({ "type": "confirm", "call_id": "u", "ok": true })).await;
    poll("the result at the provider", || rt.fake.results_received().len() == 1).await;
    assert_eq!(rt.fake.results_received()[0].1, json!({ "error": "unknown_agent" }));
    assert_eq!(tasks(&rt), 0);
    assert_eq!(voice_rows(&rt)[0]["outcome"], "unknown_agent");
}
