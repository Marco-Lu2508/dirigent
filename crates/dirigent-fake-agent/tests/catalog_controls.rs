//! CAT-15 acceptance tests: session controls through a real server and the fake agent: the snapshot in the
//! transcript, picks, validation, and the stored pick that the agent's next session starts with.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::doc_markdown, missing_docs)]

#[path = "support/fake_engine.rs"]
mod fake_engine;
#[path = "support/rig.rs"]
mod rig;

use std::collections::BTreeMap;
use std::path::Path;

use dirigent_protocol::routes;
use dirigent_types::{AgentId, ControlValue};
use rig::{Events, Rig};
use serde_json::{Value, json};

/// The controls scenario of the fake agent, with a slow prompt added so a turn can be running during a pick.
fn scenario() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("scenarios/p1_controls.json");
    let mut value: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let slow = json!({ "match": "slow", "steps": [ { "sleep_ms": 1500 }, { "message": "slow done" }, { "end": "end_turn" } ] });
    value["prompts"].as_array_mut().unwrap().insert(0, slow);
    value.to_string()
}

fn model_value(controls: &Value) -> Option<String> {
    let options = controls["options"].as_array()?;
    let model = options.iter().find(|o| o["id"] == "model")?;
    model["value"]["select"].as_str().map(str::to_owned)
}

fn effort_value(controls: &Value) -> Option<String> {
    let options = controls["options"].as_array()?;
    let effort = options.iter().find(|o| o["id"] == "effort")?;
    effort["value"]["select"].as_str().map(str::to_owned)
}

fn pick(session_id: &str, control: &str, value: &Value) -> Value {
    json!({ "session_id": session_id, "control_id": control, "value": value })
}

async fn created(rig: &Rig) -> String {
    let (status, body) = rig.create(json!({})).await;
    assert_eq!(status, 200, "{body}");
    body["id"].as_str().unwrap().to_owned()
}

/// Waits until the session reports a model snapshot with `wanted`.
async fn wait_model(events: &mut Events, sid: &str, wanted: &str) {
    events
        .session_event(sid, "controls_changed", |controls| model_value(controls).as_deref() == Some(wanted))
        .await;
}

async fn reply_of(rig: &Rig, events: &mut Events, sid: &str, text: &str) -> String {
    events.session_event(sid, "state_changed", |d| d["state"] == "idle").await;
    let (status, body) = rig.client.post(routes::PROMPT, &json!({ "session_id": sid, "text": text })).await;
    assert_eq!(status, 200, "{body}");
    events.session_event(sid, "turn_ended", |_| true).await;
    let transcript = rig.transcript(sid).await;
    let items = transcript["items"].as_array().unwrap();
    items.iter().filter(|i| i["type"] == "agent_message").filter_map(|i| i["text"].as_str()).collect()
}

// Test 3: the transcript carries the controls; a pick yields `ControlsChanged`; the next reply shows it; a reload
// still shows the snapshot; a new session of the same agent starts with the pick.
#[tokio::test]
async fn a_pick_changes_the_session_and_is_the_default_of_the_next_one() {
    let rig = Rig::start(&scenario()).await;
    let mut events = rig.events().await;
    let sid = created(&rig).await;
    wait_model(&mut events, &sid, "deep-0").await;
    let before = rig.transcript(&sid).await;
    assert_eq!(model_value(&before["detail"]["controls"]).as_deref(), Some("deep-0"), "{before}");
    let (status, ack) =
        rig.client.post(routes::SESSION_CONTROL, &pick(&sid, "model", &json!({ "select": "deep-1" }))).await;
    assert_eq!((status, &ack), (200, &json!({ "ok": true })), "{ack}");
    wait_model(&mut events, &sid, "deep-1").await;
    let reply = reply_of(&rig, &mut events, &sid, "go").await;
    assert!(reply.contains("[model=deep-1"), "the reply shows the pick: {reply}");
    let reloaded = rig.transcript(&sid).await;
    assert_eq!(model_value(&reloaded["detail"]["controls"]).as_deref(), Some("deep-1"), "{reloaded}");
    // A new session of the same agent starts with the stored pick.
    let second = created(&rig).await;
    wait_model(&mut events, &second, "deep-1").await;
    let reply = reply_of(&rig, &mut events, &second, "go").await;
    assert!(reply.contains("[model=deep-1"), "the new session starts with the pick: {reply}");
}

// Test 4: a value outside the choices is 400 (and not stored), an unknown session is 404, a pick during a running
// turn is accepted.
#[tokio::test]
async fn picks_are_validated_and_accepted_during_a_turn() {
    let rig = Rig::start(&scenario()).await;
    let mut events = rig.events().await;
    let sid = created(&rig).await;
    wait_model(&mut events, &sid, "deep-0").await;
    let bad = pick(&sid, "model", &json!({ "select": "no-such-model" }));
    let (status, body) = rig.client.post(routes::SESSION_CONTROL, &bad).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["code"], "bad_request");
    let unknown = pick(&sid, "no-such-control", &json!({ "toggle": true }));
    assert_eq!(rig.client.post(routes::SESSION_CONTROL, &unknown).await.0, 400);
    let missing = pick("no-such-session", "model", &json!({ "select": "deep-1" }));
    assert_eq!(rig.client.post(routes::SESSION_CONTROL, &missing).await.0, 404);
    // The refused value was not stored as the agent's default: a new session still starts with deep-0.
    let other = created(&rig).await;
    wait_model(&mut events, &other, "deep-0").await;
    // A pick while a turn runs is accepted.
    events.session_event(&sid, "state_changed", |d| d["state"] == "idle").await;
    let (status, _) =
        rig.client.post(routes::PROMPT, &json!({ "session_id": sid, "text": "slow please" })).await;
    assert_eq!(status, 200);
    events.session_event(&sid, "state_changed", |d| d["state"] == "running").await;
    let (status, body) =
        rig.client.post(routes::SESSION_CONTROL, &pick(&sid, "model", &json!({ "select": "deep-1" }))).await;
    assert_eq!(status, 200, "{body}");
    wait_model(&mut events, &sid, "deep-1").await;
    events.session_event(&sid, "turn_ended", |_| true).await;
}

// Stored picks that the agent no longer offers are skipped; the ones it still offers are applied.
#[tokio::test]
async fn stored_picks_the_agent_no_longer_offers_are_skipped() {
    let picks = BTreeMap::from([
        ("model".to_owned(), ControlValue::Select("retired-model".to_owned())),
        ("effort".to_owned(), ControlValue::Select("high".to_owned())),
        ("vanished".to_owned(), ControlValue::Toggle(true)),
    ]);
    let rig = Rig::start_with(&scenario(), |store| {
        store.put_default_picks(&AgentId::new("demo"), &picks).unwrap();
    })
    .await;
    let mut events = rig.events().await;
    let sid = created(&rig).await;
    events.session_event(&sid, "controls_changed", |c| effort_value(c).as_deref() == Some("high")).await;
    let controls = rig.transcript(&sid).await["detail"]["controls"].clone();
    assert_eq!(
        model_value(&controls).as_deref(),
        Some("deep-0"),
        "the retired model was skipped: {controls}"
    );
    assert_eq!(effort_value(&controls).as_deref(), Some("high"), "{controls}");
}

// `agents/controls` is a probe session: the controls come without any session.
#[tokio::test]
async fn agent_controls_come_from_a_probe_session() {
    let rig = Rig::start(&scenario()).await;
    let (status, controls) = rig.client.post(routes::AGENTS_CONTROLS, &json!({ "agent_id": "demo" })).await;
    assert_eq!(status, 200, "{controls}");
    assert_eq!(model_value(&controls).as_deref(), Some("deep-0"));
    let (_, list) = rig.client.post(routes::LIST_SESSIONS, &json!({})).await;
    assert_eq!(list["sessions"].as_array().unwrap().len(), 0, "a probe leaves no session");
}
