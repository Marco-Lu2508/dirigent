//! Acceptance tests 5–7 of P1-PRT3: heartbeat broadcast, roster pushes, and the
//! sub-agent family; plus test 10, prompt admission after abort.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use dirigent_fake_prime::Scenario;
use serde_json::json;
use support::{Client, attach, create_session, prompt, setup};

/// 5. `heartbeat_set` answers and broadcasts `heartbeats_changed` to two connections.
#[tokio::test]
async fn heartbeat_set_broadcasts_to_two_connections() {
    let (fake, mut a) = setup(Scenario::default()).await;
    let mut b = Client::connect(&fake.socket).await;
    b.frame().await.expect("hello");
    let active = create_session(&mut a).await;

    let r = a
        .request(json!({"type": "heartbeat_set", "activeSessionId": active,
            "schedule": "every 1h", "prompt": "status"}))
        .await;
    assert_eq!(r["success"], true);
    assert_eq!(r["data"]["heartbeat"]["schedule"]["kind"], "interval");

    a.until(|v| v["type"] == "heartbeats_changed").await;
    b.until(|v| v["type"] == "heartbeats_changed").await;
    fake.stop();
}

/// 6. The roster snapshot, then a running and an idle push around a prompt.
#[tokio::test]
async fn roster_pushes_running_then_idle() {
    let (fake, mut client) = setup(Scenario::default()).await;
    let active = create_session(&mut client).await;
    let snap = client.request(json!({"type": "roster_subscribe"})).await;
    assert!(snap["data"]["roster"].is_array());

    attach(&mut client, &active).await;
    prompt(&mut client, &active, "go").await;
    let running =
        client.until(|v| v["type"] == "roster_update" && v["changed"][0]["status"] == "running").await;
    assert_eq!(running["changed"][0]["summary"]["activeSessionId"], active);
    client.until(|v| v["type"] == "roster_update" && v["changed"][0]["status"] == "idle").await;
    fake.stop();
}

/// 7. The family scenario emits `rlm_child_update` at three levels with `parentId`,
///    and `get_rlm_children` lists the children of the parent.
#[tokio::test]
async fn family_emits_three_levels() {
    let family = json!([
        {"id": "child-1", "parentId": "PARENT", "label": "child", "status": "done"},
        {"id": "grand-1", "parentId": "child-1", "label": "grand", "status": "done"},
        {"id": "great-1", "parentId": "grand-1", "label": "great", "status": "done"},
    ]);
    let scenario = Scenario { family: family.as_array().expect("array").clone(), ..Scenario::default() };
    let (fake, mut client) = setup(scenario).await;
    let active = create_session(&mut client).await;
    attach(&mut client, &active).await;
    prompt(&mut client, &active, "start").await;

    let mut ids = Vec::new();
    for _ in 0..3 {
        let ev = client.until(|v| v["event"]["type"] == "rlm_child_update").await;
        ids.push(ev["event"]["child"]["id"].as_str().expect("id").to_string());
        assert!(ev["event"]["child"]["parentId"].is_string());
    }
    assert_eq!(ids, ["child-1", "grand-1", "great-1"]);

    let kids = client.request(json!({"type": "get_rlm_children", "activeSessionId": active})).await;
    assert_eq!(kids["success"], true);
    assert!(kids["data"]["children"].is_array());
    fake.stop();
}

/// 10. A plain prompt right after abort is refused with Prime's exact message;
///     with streamingBehavior it is admitted.
#[tokio::test]
async fn prompt_after_abort_needs_streaming_behavior() {
    let (fake, mut client) = setup(Scenario::default()).await;
    let active = create_session(&mut client).await;
    attach(&mut client, &active).await;
    client.request(json!({"type": "abort", "activeSessionId": active})).await;

    let refused =
        client.request(json!({"type": "prompt", "activeSessionId": active, "message": "again"})).await;
    assert_eq!(refused["success"], false);
    assert_eq!(refused["error"], "Cannot admit a session action while queued session input is suspended.");

    let admitted = prompt(&mut client, &active, "again").await;
    assert_eq!(admitted["success"], true);
    fake.stop();
}
