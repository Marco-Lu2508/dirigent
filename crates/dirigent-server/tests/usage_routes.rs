//! Acceptance tests of PI24: the usage query routes (auth, range checks, cost rules, cache hit rate, breakdown totals).
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use dirigent_protocol::routes;
use dirigent_store::usage::UsageRow;
use serde_json::{Value, json};
use support::{Client, TestServer};

/// One stored row with the given counts.
fn row(day: &str, model: &str, agent: &str, session: &str, input: u64, cache_read: u64) -> UsageRow {
    UsageRow {
        day: day.to_owned(),
        project: "proj".to_owned(),
        agent: agent.to_owned(),
        model: model.to_owned(),
        session: session.to_owned(),
        input,
        output: 10,
        cache_read,
        cache_write: 5,
        sessions_turns: 1,
    }
}

/// Seeds three rows: two agents, one priced model and one unpriced model.
fn seed(server: &TestServer) {
    server
        .app
        .store
        .usage_upsert_day(&[
            row("2026-03-01", "claude-sonnet-4-5", "claude", "s1", 1_000_000, 300),
            row("2026-03-02", "claude-sonnet-4-5", "claude", "s2", 500, 100),
            row("2026-03-02", "mystery-model", "codex", "s3", 40, 0),
        ])
        .expect("seed");
}

/// Posts a body to a usage route with an authenticated client and returns the status and parsed body.
async fn post(client: &Client, path: &str, body: &Value) -> (u16, Value) {
    client.post_json(path, body).await
}

#[tokio::test]
async fn unauthenticated_usage_routes_answer_401() {
    let server = TestServer::start().await;
    let http = reqwest::Client::new();
    let body = json!({ "from_day": "2026-03-01", "to_day": "2026-03-02", "group": "agent" });
    for path in [routes::USAGE_SUMMARY, routes::USAGE_HEATMAP, routes::USAGE_BREAKDOWN] {
        let resp = http.post(format!("http://{}{path}", server.addr)).json(&body).send().await.expect("post");
        assert_eq!(resp.status().as_u16(), 401, "{path} must require a session");
    }
}

#[tokio::test]
async fn range_of_367_days_is_refused_and_366_is_accepted() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, _) =
        post(&client, routes::USAGE_SUMMARY, &json!({ "from_day": "2026-01-01", "to_day": "2027-01-02" }))
            .await;
    assert_eq!(status, 400, "367 days must be refused");
    let (status, _) =
        post(&client, routes::USAGE_SUMMARY, &json!({ "from_day": "2026-01-01", "to_day": "2027-01-01" }))
            .await;
    assert_eq!(status, 200, "366 days must be accepted");
}

#[tokio::test]
async fn unknown_group_and_reversed_range_are_refused() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, _) = post(
        &client,
        routes::USAGE_BREAKDOWN,
        &json!({ "from_day": "2026-03-01", "to_day": "2026-03-02", "group": "color" }),
    )
    .await;
    assert_eq!(status, 400, "an unknown group is refused");
    let (status, _) =
        post(&client, routes::USAGE_SUMMARY, &json!({ "from_day": "2026-03-02", "to_day": "2026-03-01" }))
            .await;
    assert_eq!(status, 400, "a reversed range is refused");
}

#[tokio::test]
async fn breakdown_by_agent_sums_to_the_summary_totals() {
    let server = TestServer::start().await;
    seed(&server);
    let client = Client::pair(&server).await;
    let range = json!({ "from_day": "2026-03-01", "to_day": "2026-03-02" });
    let (_, summary) = post(&client, routes::USAGE_SUMMARY, &range).await;
    let mut by_agent = range.clone();
    by_agent["group"] = json!("agent");
    let (status, breakdown) = post(&client, routes::USAGE_BREAKDOWN, &by_agent).await;
    assert_eq!(status, 200);
    let groups = breakdown["groups"].as_array().expect("groups");
    let sum = |field: &str| -> u64 { groups.iter().map(|g| g[field].as_u64().unwrap()).sum() };
    assert_eq!(sum("input"), summary["totals"]["input"].as_u64().unwrap());
    assert_eq!(sum("output"), summary["totals"]["output"].as_u64().unwrap());
    assert_eq!(sum("cache_read"), summary["totals"]["cache_read"].as_u64().unwrap());
    assert_eq!(sum("cache_write"), summary["totals"]["cache_write"].as_u64().unwrap());
}

#[tokio::test]
async fn cache_hit_rate_is_integer_permille() {
    let server = TestServer::start().await;
    seed(&server);
    let client = Client::pair(&server).await;
    let (_, summary) =
        post(&client, routes::USAGE_SUMMARY, &json!({ "from_day": "2026-03-01", "to_day": "2026-03-02" }))
            .await;
    // input = 1_000_000 + 500 + 40, cache_read = 300 + 100 + 0.
    let input: u64 = 1_000_540;
    let cache_read: u64 = 400;
    let expected = cache_read * 1000 / (input + cache_read);
    assert_eq!(summary["cache_hit_rate_permille"].as_u64().unwrap(), expected);
}

#[tokio::test]
async fn unpriced_model_has_null_cost_and_is_listed() {
    let server = TestServer::start().await;
    seed(&server);
    let client = Client::pair(&server).await;
    let (_, summary) = post(
        &client,
        routes::USAGE_SUMMARY,
        &json!({ "from_day": "2026-03-01", "to_day": "2026-03-02", "group": "model" }),
    )
    .await;
    assert_eq!(summary["unpriced_models"], json!(["mystery-model"]));
    let groups = summary["groups"].as_array().unwrap();
    let mystery = groups.iter().find(|g| g["key"] == "mystery-model").unwrap();
    assert!(mystery["cost_micros"].is_null(), "an unpriced model shows no cost, never zero");
    let sonnet = groups.iter().find(|g| g["key"] == "claude-sonnet-4-5").unwrap();
    assert!(sonnet["cost_micros"].is_i64(), "a priced model has a known cost");
    // The total is the known sum (sonnet rows only), and the unpriced flag above says that some costs are missing.
    assert_eq!(summary["totals"]["cost_micros"], sonnet["cost_micros"], "total = sum of known rows");
    assert!(summary["price_list_as_of"].as_str().unwrap().starts_with("2026-"));
}

#[tokio::test]
async fn heatmap_lists_every_day_of_the_range() {
    let server = TestServer::start().await;
    seed(&server);
    let client = Client::pair(&server).await;
    let (status, body) =
        post(&client, routes::USAGE_HEATMAP, &json!({ "from_day": "2026-03-01", "to_day": "2026-03-03" }))
            .await;
    assert_eq!(status, 200);
    let cells = body["cells"].as_array().unwrap();
    assert_eq!(cells.len(), 3, "zero days are listed too");
    assert_eq!(cells[2]["tokens"], 0);
}
