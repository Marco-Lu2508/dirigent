//! Acceptance tests of PB13: canvas board routes and their events. Synthetic data only; loopback server.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use std::time::Duration;

use dirigent_protocol::CSRF_HEADER;
use reqwest::Method;
use serde_json::{Value, json};
use support::ws::Events;
use support::{Client, TestServer};

const BOARDS: &str = "/api/v1/canvas/boards";
/// Longest a single event or request may take in these tests.
const WAIT: Duration = Duration::from_secs(5);

fn items_path(board: &str) -> String {
    format!("{BOARDS}/{board}/items")
}

fn item_path(board: &str, item: u64) -> String {
    format!("{BOARDS}/{board}/items/{item}")
}

/// A valid note at (1, 2), 30 by 40, ref `note-1`.
fn add_body() -> Value {
    json!({"kind": "note", "x": 1.0, "y": 2.0, "w": 30.0, "h": 40.0, "z": 0, "ref_id": "note-1"})
}

/// Creates a board through the route and returns its identifier.
async fn create_board(client: &Client) -> String {
    let (status, body) = client.post_json(BOARDS, &json!({"name": "main"})).await;
    assert_eq!(status, 201);
    body["board"].as_str().expect("board id").to_owned()
}

/// The items of a board, read through the route.
async fn list_items(client: &Client, board: &str) -> Vec<Value> {
    let resp = client.http.get(format!("{}{}", client.base, items_path(board))).send().await.expect("get");
    assert_eq!(resp.status(), 200);
    let body: Value = resp.json().await.expect("json");
    body["items"].as_array().expect("items").clone()
}

/// Sends one request. `csrf` decides whether the CSRF header is set; returns the status and the parsed body.
async fn send(client: &Client, method: Method, path: &str, csrf: bool, body: Option<&Value>) -> (u16, Value) {
    let mut req = client.http.request(method, format!("{}{path}", client.base));
    if csrf {
        req = req.header(CSRF_HEADER, &client.csrf);
    }
    if let Some(body) = body {
        req = req.json(body);
    }
    let resp = req.send().await.expect("request");
    let status = resp.status().as_u16();
    (status, resp.json::<Value>().await.unwrap_or(Value::Null))
}

/// Matches a global frame whose event is canvas with the given inner type (`moved`, `added`, `removed`).
fn canvas_frame(kind: &'static str) -> impl Fn(&Value) -> bool {
    move |frame| {
        frame["type"] == "global"
            && frame["event"]["type"] == "canvas"
            && frame["event"]["data"]["type"] == kind
    }
}

/// Test 1: a board and an item are created (201 and 201), and `items` returns the one item.
#[tokio::test]
async fn create_board_and_item_then_list() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let board = create_board(&client).await;
    let (status, body) = client.post_json(&items_path(&board), &add_body()).await;
    assert_eq!(status, 201);
    assert_eq!(body["id"], json!(1));
    assert_eq!(list_items(&client, &board).await.len(), 1);
}

/// Test 2: an add without the CSRF token is 403 and the board stays empty.
#[tokio::test]
async fn add_without_csrf_is_403_and_stores_nothing() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let board = create_board(&client).await;
    let (status, _) = send(&client, Method::POST, &items_path(&board), false, Some(&add_body())).await;
    assert_eq!(status, 403);
    assert_eq!(list_items(&client, &board).await.len(), 0);
}

/// Test 3: a move to a non-number (`"NaN"`, JSON cannot carry a real NaN) is 422 and the position stays.
#[tokio::test]
async fn move_to_nan_is_422_and_position_unchanged() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let board = create_board(&client).await;
    client.post_json(&items_path(&board), &add_body()).await;
    let (status, _) =
        send(&client, Method::PATCH, &item_path(&board, 1), true, Some(&json!({"x": "NaN", "y": 2.0}))).await;
    assert_eq!(status, 422);
    let items = list_items(&client, &board).await;
    assert_eq!(items[0]["x"], json!(1.0));
}

/// Test 4: after subscribing, one move yields exactly one `canvas moved` frame with the new coordinates. The moved
/// frame's sequence number is the added frame's plus one, so no second publish sits between them.
#[tokio::test]
async fn move_publishes_exactly_one_moved_event() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    // Subscribe before any event exists: resume at sequence 0 (the fresh server's position) goes live.
    let mut events = Events::open(&server, Some(0)).await;
    let board = create_board(&client).await;
    let (status, _) = client.post_json(&items_path(&board), &add_body()).await;
    assert_eq!(status, 201);
    let added = events.wait_for("added", canvas_frame("added"), WAIT).await;
    let (status, _) =
        send(&client, Method::PATCH, &item_path(&board, 1), true, Some(&json!({"x": 5.0, "y": 6.0}))).await;
    assert_eq!(status, 204);
    let moved = events.wait_for("moved", canvas_frame("moved"), WAIT).await;
    assert_eq!(moved["seq"].as_u64().expect("seq"), added["seq"].as_u64().expect("seq") + 1);
    assert_eq!(moved["event"]["data"]["id"], json!(1));
    assert_eq!(moved["event"]["data"]["x"], json!(5.0));
    assert_eq!(moved["event"]["data"]["y"], json!(6.0));
}

/// Test 5: 200 adds succeed; the 201st is 409 with the `board_full` code and nothing more is stored.
#[tokio::test]
async fn two_hundred_and_first_item_is_409() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let board = create_board(&client).await;
    for _ in 0..200 {
        let (status, _) = client.post_json(&items_path(&board), &add_body()).await;
        assert_eq!(status, 201);
    }
    let (status, body) = client.post_json(&items_path(&board), &add_body()).await;
    assert_eq!(status, 409);
    assert_eq!(body["code"], json!("board_full"));
    assert_eq!(list_items(&client, &board).await.len(), 200);
}

/// Test 6: a remove without the CSRF token is 403 and the item stays; with the token it is 204.
#[tokio::test]
async fn delete_without_csrf_is_403_and_item_stays() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let board = create_board(&client).await;
    client.post_json(&items_path(&board), &add_body()).await;
    let (status, _) = send(&client, Method::DELETE, &item_path(&board, 1), false, None).await;
    assert_eq!(status, 403);
    assert_eq!(list_items(&client, &board).await.len(), 1);
    let (status, _) = send(&client, Method::DELETE, &item_path(&board, 1), true, None).await;
    assert_eq!(status, 204);
    assert_eq!(list_items(&client, &board).await.len(), 0);
}

/// Test 7: an unknown board is 404 on items and on add.
#[tokio::test]
async fn unknown_board_is_404() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let resp =
        client.http.get(format!("{}{}", client.base, items_path("no-such-board"))).send().await.expect("get");
    assert_eq!(resp.status(), 404);
    let (status, _) = client.post_json(&items_path("no-such-board"), &add_body()).await;
    assert_eq!(status, 404);
}
