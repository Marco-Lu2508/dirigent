//! HTTP acceptance tests: a real server on 127.0.0.1 with a scripted reply file.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::net::SocketAddr;

use dirigent_fake_llm::{Script, router};
use serde_json::{Value, json};
use tokio::net::TcpListener;

const SCRIPT: &str = r#"{
  "models": ["fake-a", "fake-b"],
  "replies": [
    { "content": "Hello world", "chunks": ["Hel", "lo ", "world"] },
    { "tool_calls": [ { "id": "call_1", "name": "terminal", "arguments": { "command": "echo hi" } } ] },
    { "content": "done" }
  ]
}"#;

async fn start(text: &str) -> SocketAddr {
    let script = Script::from_json(text).expect("valid script");
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        axum::serve(listener, router(script)).await.expect("serve");
    });
    addr
}

fn chat_body(model: &str, stream: bool) -> Value {
    json!({
        "model": model,
        "stream": stream,
        "messages": [{ "role": "user", "content": "hi" }],
    })
}

async fn post_chat(addr: SocketAddr, body: &Value) -> reqwest::Response {
    reqwest::Client::new()
        .post(format!("http://{addr}/v1/chat/completions"))
        .json(body)
        .send()
        .await
        .expect("request")
}

#[tokio::test]
async fn lists_scripted_models() {
    let addr = start(SCRIPT).await;
    let body: Value =
        reqwest::get(format!("http://{addr}/v1/models")).await.expect("get").json().await.expect("json");
    let ids: Vec<&str> =
        body["data"].as_array().expect("data array").iter().map(|m| m["id"].as_str().expect("id")).collect();
    assert_eq!(ids, ["fake-a", "fake-b"]);
}

#[tokio::test]
async fn streamed_reply_arrives_as_chunks_then_done() {
    let addr = start(SCRIPT).await;
    let response = post_chat(addr, &chat_body("fake-a", true)).await;
    assert_eq!(response.status(), 200);
    let content_type =
        response.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
    assert!(content_type.starts_with("text/event-stream"), "{content_type}");
    let text = response.text().await.expect("body");
    let pieces: Vec<String> = text
        .split("\n\n")
        .filter_map(|event| event.strip_prefix("data: "))
        .filter(|data| *data != "[DONE]")
        .filter_map(|data| serde_json::from_str::<Value>(data).ok())
        .filter_map(|chunk| chunk["choices"][0]["delta"]["content"].as_str().map(str::to_owned))
        .filter(|piece| !piece.is_empty())
        .collect();
    assert_eq!(pieces.concat(), "Hello world");
    assert_eq!(pieces, ["Hel", "lo ", "world"]);
    assert!(text.trim_end().ends_with("data: [DONE]"));
}

#[tokio::test]
async fn tool_call_round_trip_over_http() {
    let addr = start(SCRIPT).await;
    // First request consumes the text reply; second consumes the tool call reply.
    let _ = post_chat(addr, &chat_body("fake-a", false)).await;
    let response = post_chat(addr, &chat_body("fake-b", false)).await;
    let body: Value = response.json().await.expect("json");
    let choice = &body["choices"][0];
    assert_eq!(choice["finish_reason"], "tool_calls");
    let call = &choice["message"]["tool_calls"][0];
    assert_eq!(call["id"], "call_1");
    assert_eq!(call["function"]["name"], "terminal");
    let arguments: Value = serde_json::from_str(call["function"]["arguments"].as_str().expect("string"))
        .expect("arguments are JSON text");
    assert_eq!(arguments["command"], "echo hi");

    // The client returns the tool result; the third reply is plain text and ends the turn.
    let follow_up = json!({
        "model": "fake-b",
        "messages": [
            { "role": "user", "content": "hi" },
            { "role": "tool", "tool_call_id": "call_1", "content": "hi" },
        ],
    });
    let final_body: Value = post_chat(addr, &follow_up).await.json().await.expect("json");
    assert_eq!(final_body["choices"][0]["message"]["content"], "done");
    assert_eq!(final_body["choices"][0]["finish_reason"], "stop");
}

#[tokio::test]
async fn unknown_model_is_rejected_without_consuming_a_reply() {
    let addr = start(SCRIPT).await;
    let rejected = post_chat(addr, &chat_body("gpt-nope", false)).await;
    assert_eq!(rejected.status(), 404);
    let served: Value = post_chat(addr, &chat_body("fake-a", false)).await.json().await.expect("json");
    assert_eq!(served["choices"][0]["message"]["content"], "Hello world");
}

#[tokio::test]
async fn exhausted_script_returns_conflict() {
    let addr = start(r#"{ "models": ["m"], "replies": [ { "content": "only" } ] }"#).await;
    let _ = post_chat(addr, &chat_body("m", false)).await;
    let response = post_chat(addr, &chat_body("m", false)).await;
    assert_eq!(response.status(), 409);
}

const CONDITIONAL: &str = r#"{
  "models": ["m"],
  "replies": [
    { "when": { "system_contains": "name chat sessions" }, "repeat": true, "content": "title" },
    { "when": { "user_contains": "ask" }, "tool_calls": [ { "id": "c1", "name": "clarify", "arguments": {} } ] },
    { "when": { "tool_result_for": "c1" }, "content": "after tool" },
    { "content": "plain" }
  ]
}"#;

async fn content_for(addr: SocketAddr, messages: Value) -> Value {
    let body = json!({ "model": "m", "messages": messages });
    let reply: Value = post_chat(addr, &body).await.json().await.expect("json");
    reply["choices"][0]["message"].clone()
}

#[tokio::test]
async fn conditions_pick_replies_independent_of_request_order() {
    let addr = start(CONDITIONAL).await;
    // A title request arrives first and between the turns, as Hermes sends it; it never uses up a turn's reply.
    let sys = json!({ "role": "system", "content": "You name chat sessions." });
    let user = json!({ "role": "user", "content": "please ask me" });
    assert_eq!(content_for(addr, json!([sys, user])).await["content"], "title");
    let call = content_for(addr, json!([user])).await;
    assert_eq!(call["tool_calls"][0]["id"], "c1");
    assert_eq!(
        content_for(addr, json!([sys, user])).await["content"],
        "title",
        "a repeat reply stays available"
    );
    let tool = json!({ "role": "tool", "tool_call_id": "c1", "content": "{}" });
    assert_eq!(content_for(addr, json!([user, tool])).await["content"], "after tool");
    // Nothing conditional matches: the unconditional reply, once.
    let other = json!({ "role": "user", "content": "hello" });
    assert_eq!(content_for(addr, json!([other])).await["content"], "plain");
}
