//! Wave 6.5 personal assistants: create, list, update and delete over HTTP,
//! persisted in the settings store.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use dirigent_protocol::routes;
use serde_json::json;
use support::{Client, TestServer};

#[tokio::test]
async fn assistants_crud_round_trip() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;

    // Empty list first.
    let (status, listed) = client.post_json(routes::ASSISTANTS, &json!({})).await;
    assert_eq!(status, 200);
    assert_eq!(listed["assistants"].as_array().unwrap().len(), 0);

    // Create.
    let (status, created) = client
        .post_json(
            routes::ASSISTANTS,
            &json!({
                "name": "Reviewer",
                "agent_id": "mock",
                "options": { "model": "m1" },
                "standing_instructions": "Be strict.",
            }),
        )
        .await;
    assert_eq!(status, 200, "create: {created}");
    let assistants = created["assistants"].as_array().unwrap();
    assert_eq!(assistants.len(), 1);
    let id = assistants[0]["id"].as_str().unwrap().to_owned();
    assert_ne!(id, "");
    assert_eq!(assistants[0]["name"], "Reviewer");
    assert_eq!(assistants[0]["agent_id"], "mock");
    assert_eq!(assistants[0]["standing_instructions"], "Be strict.");

    // Update by id.
    let (status, updated) = client
        .post_json(routes::ASSISTANTS, &json!({ "id": id, "name": "Reviewer II", "agent_id": "mock" }))
        .await;
    assert_eq!(status, 200, "update: {updated}");
    let assistants = updated["assistants"].as_array().unwrap();
    assert_eq!(assistants.len(), 1);
    assert_eq!(assistants[0]["name"], "Reviewer II");

    // Delete; a second delete is a 404.
    let (status, _) = client.post_json(routes::ASSISTANT_DELETE, &json!({ "id": id })).await;
    assert_eq!(status, 200);
    let (status, listed) = client.post_json(routes::ASSISTANTS, &json!({})).await;
    assert_eq!(status, 200);
    assert_eq!(listed["assistants"].as_array().unwrap().len(), 0);
    let (status, _) = client.post_json(routes::ASSISTANT_DELETE, &json!({ "id": id })).await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn assistant_with_empty_name_is_refused() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, _) =
        client.post_json(routes::ASSISTANTS, &json!({ "name": "  ", "agent_id": "mock" })).await;
    assert_eq!(status, 400);
}
