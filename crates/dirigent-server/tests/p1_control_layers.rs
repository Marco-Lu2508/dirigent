//! CAT-15 single-layer tests. The server checks a control pick before the driver sees it, and skips stored default
//! picks the agent no longer offers. These tests use a driver that accepts every value, so the driver layer
//! (`controls::validate`) cannot refuse what the server lets through: each test fails when the server check alone
//! is removed.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, missing_docs)]
mod support;

use dirigent_protocol::routes;
use dirigent_types::{ControlChoice, ControlKind, ControlOption, ControlSource, ControlValue};
use serde_json::json;
use support::accepting::{AcceptingDriver, received};
use support::ws::{Events, FRAME_WAIT};
use support::{Client, TestOptions, TestServer};

/// A select control whose choices are `choices` and whose current value is `value`.
fn select(id: &str, kind: ControlKind, value: &str, choices: &[&str]) -> ControlOption {
    ControlOption {
        id: id.to_owned(),
        name: id.to_owned(),
        description: None,
        kind,
        source: ControlSource::ConfigOption,
        value: ControlValue::Select(value.to_owned()),
        choices: choices
            .iter()
            .map(|c| ControlChoice {
                value: (*c).to_owned(),
                name: (*c).to_owned(),
                description: None,
                group: None,
            })
            .collect(),
    }
}

/// The controls of the accepting agent `acc`: a model (`alpha`, `beta`) and an effort (`low`, `high`).
fn offered() -> Vec<ControlOption> {
    vec![
        select("model", ControlKind::Model, "alpha", &["alpha", "beta"]),
        select("effort", ControlKind::Reasoning, "low", &["low", "high"]),
    ]
}

fn select_value(value: &str) -> ControlValue {
    ControlValue::Select(value.to_owned())
}

/// Starts a server whose only agent is `acc`, a driver offering [`offered`] and accepting every value.
async fn server_with(driver: AcceptingDriver) -> TestServer {
    TestServer::start_with(TestOptions { agents: Some(vec![driver.arc()]), ..TestOptions::default() }).await
}

/// Creates a session on `acc` and waits until it is idle. Returns the client and the session id.
async fn idle_session(server: &TestServer) -> (Client, Events, String) {
    let client = Client::pair(server).await;
    let seq0 = server.hub.server_seq();
    let (status, created) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "acc" })).await;
    assert_eq!(status, 200, "{created}");
    let id = created["id"].as_str().expect("id").to_owned();
    let mut events = Events::open(server, Some(seq0)).await;
    events
        .wait_for(
            "the new session to become idle",
            |m| {
                m["type"] == "event"
                    && m["event"]["kind"]["type"] == "state_changed"
                    && m["event"]["kind"]["data"]["state"] == "idle"
            },
            FRAME_WAIT,
        )
        .await;
    (client, events, id)
}

/// Layer A, pick check: a value outside the offered choices is 400 and never reaches the driver. A value the agent
/// offers is still accepted, so the refusal is not a blanket error.
#[tokio::test]
async fn a_value_outside_the_offered_choices_is_refused_before_the_driver_is_asked() {
    let driver = AcceptingDriver::new("acc", offered());
    let sets = driver.sets();
    let server = server_with(driver).await;
    let (client, _events, id) = idle_session(&server).await;

    let refused = json!({ "session_id": id, "control_id": "model", "value": { "select": "gamma" } });
    let (status, body) = client.post_json(routes::SESSION_CONTROL, &refused).await;
    assert_eq!(status, 400, "an unoffered value must be refused: {body}");
    assert!(received(&sets).is_empty(), "the driver was asked anyway: {:?}", received(&sets));

    let offered_value = json!({ "session_id": id, "control_id": "model", "value": { "select": "beta" } });
    let (status, body) = client.post_json(routes::SESSION_CONTROL, &offered_value).await;
    assert_eq!(status, 200, "an offered value must be accepted: {body}");
    assert_eq!(received(&sets), vec![("model".to_owned(), select_value("beta"))]);
}
