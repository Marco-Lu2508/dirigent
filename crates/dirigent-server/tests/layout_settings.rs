//! TERM15 acceptance test 5: a layout with a nested split saved through `SETTINGS_UPDATE` comes back unchanged from
//! `SETTINGS_GET`, and an out-of-range ratio is refused with a 400 that leaves the stored layout alone.
#![allow(clippy::expect_used, clippy::unwrap_used)]
mod support;

use dirigent_protocol::routes;
use serde_json::{Value, json};
use support::{Client, TestServer};

/// Sessions on the left (0.3); the right side split vertically into terminal (top) and logs (bottom).
fn nested_layout() -> Value {
    json!({
        "root": {
            "split": {
                "axis": "horizontal",
                "ratio": 0.3,
                "a": { "pane": { "panel": "sessions", "tabs": [] } },
                "b": {
                    "split": {
                        "axis": "vertical",
                        "ratio": 0.6,
                        "a": { "pane": { "panel": "terminal", "tabs": [] } },
                        "b": { "pane": { "panel": "logs", "tabs": [] } }
                    }
                }
            }
        }
    })
}

/// Test 5: the nested layout round-trips through the settings route unchanged.
#[tokio::test]
async fn nested_layout_round_trips_through_settings() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let layout = nested_layout();
    let (status, body) =
        client.post_json(routes::SETTINGS_UPDATE, &json!({ "patch": { "layout": layout } })).await;
    assert_eq!(status, 200, "patch refused: {body}");
    assert_eq!(body["layout"], layout);

    let (_, got) = client.post_json(routes::SETTINGS_GET, &json!({})).await;
    assert_eq!(got["layout"], layout);
}

/// Test 5b: an out-of-range ratio in a nested split is refused, and the stored layout does not change.
#[tokio::test]
async fn out_of_range_layout_ratio_is_refused() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (_, before) = client.post_json(routes::SETTINGS_GET, &json!({})).await;
    let mut bad = nested_layout();
    bad["root"]["split"]["b"]["split"]["ratio"] = json!(0.05);
    let (status, _) =
        client.post_status(routes::SETTINGS_UPDATE, &json!({ "patch": { "layout": bad } })).await;
    assert_eq!(status.as_u16(), 400);
    let (_, after) = client.post_json(routes::SETTINGS_GET, &json!({})).await;
    assert_eq!(before, after);
}
