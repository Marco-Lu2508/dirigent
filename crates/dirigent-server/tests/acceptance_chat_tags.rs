//! Acceptance tests of CX9: tag routes and mention candidate routes.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use dirigent_protocol::CSRF_HEADER;
use dirigent_server::sessions::now_ms;
use dirigent_types::{AgentId, SessionId, SessionInfo, SessionState, Tag};
use serde_json::{Value, json};
use support::{Client, TestServer};

const TAGS: &str = "/api/v1/tags";
const SESSIONS: &str = "/api/v1/sessions";
const CANDIDATES: &str = "/api/v1/sessions/mention-candidates";

/// Inserts an active, empty session with the given id straight into the store.
fn insert(server: &TestServer, id: &str) -> SessionId {
    let now = now_ms();
    let session = SessionId::new(id);
    server
        .app
        .store
        .insert_session(&SessionInfo {
            id: session.clone(),
            agent_id: AgentId::new("mock"),
            title: format!("title {id}"),
            cwd: "/".to_owned(),
            state: SessionState::Idle,
            created_at_ms: now,
            updated_at_ms: now,
            project_id: None,
            archived_at_ms: None,
            forked_from: None,
            activity: None,
            agent_session_id: None,
            profile: None,
        })
        .expect("insert session");
    session
}

/// PUT with the CSRF header and a JSON body; returns the status and the parsed body.
async fn put_json(client: &Client, path: &str, body: &Value) -> (u16, Value) {
    let resp = client
        .http
        .put(format!("{}{path}", client.base))
        .header(CSRF_HEADER, &client.csrf)
        .json(body)
        .send()
        .await
        .expect("put");
    let status = resp.status().as_u16();
    (status, resp.json::<Value>().await.unwrap_or(Value::Null))
}

/// GET a path; returns the status and the parsed body.
async fn get_json(client: &Client, path: &str) -> (u16, Value) {
    let resp = client.http.get(format!("{}{path}", client.base)).send().await.expect("get");
    let status = resp.status().as_u16();
    (status, resp.json::<Value>().await.unwrap_or(Value::Null))
}

/// Test 1: an uppercase tag fails the whole request with 400 and nothing is written.
#[tokio::test]
async fn invalid_tag_is_400_and_writes_nothing() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let s = insert(&server, "cx9-tags-s1");
    let (status, _) = put_json(
        &client,
        &format!("/api/v1/sessions/{}/tags", s.as_str()),
        &json!({"tags": ["Alpha", "beta"]}),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(server.app.store.tags_of(&s).expect("tags"), Vec::<Tag>::new());
}

/// Test 2: a valid set is stored and the counts list each tag once per session.
#[tokio::test]
async fn valid_tags_are_stored_and_counted() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let s = insert(&server, "cx9-tags-s2");
    let (status, body) = put_json(
        &client,
        &format!("/api/v1/sessions/{}/tags", s.as_str()),
        &json!({"tags": ["alpha", "beta"]}),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let (status, counts) = get_json(&client, TAGS).await;
    assert_eq!(status, 200);
    let pairs = counts["counts"].as_array().expect("counts array");
    let count_of =
        |tag: &str| pairs.iter().find(|pair| pair[0] == tag).map(|pair| pair[1].as_u64().expect("count"));
    assert_eq!(count_of("alpha"), Some(1));
    assert_eq!(count_of("beta"), Some(1));
}

/// Test 3: a valid tag lists the session once; an uppercase tag is 400, not an empty list.
#[tokio::test]
async fn sessions_by_tag_lists_and_rejects_invalid_tag() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let s = insert(&server, "cx9-tags-s3");
    server.app.store.set_tags(&s, &[Tag::new("alpha").expect("tag")]).expect("set");
    let (status, body) = get_json(&client, &format!("{SESSIONS}?tag=alpha")).await;
    assert_eq!(status, 200);
    let found = body["sessions"].as_array().expect("sessions");
    assert_eq!(found.iter().filter(|id| id.as_str() == Some(s.as_str())).count(), 1);
    let (status, _) = get_json(&client, &format!("{SESSIONS}?tag=ALPHA")).await;
    assert_eq!(status, 400);
}

/// Test 4: a limit above 200 is 400.
#[tokio::test]
async fn sessions_by_tag_rejects_limit_above_max() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, _) = get_json(&client, &format!("{SESSIONS}?tag=alpha&limit=500")).await;
    assert_eq!(status, 400);
}

/// Test 5: a candidate prefix shorter than 8 characters is 400.
#[tokio::test]
async fn candidates_reject_short_prefix() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, _) = get_json(&client, &format!("{CANDIDATES}?q=ab")).await;
    assert_eq!(status, 400);
}

/// Test 6: the caller's own session is never a candidate; the other one is; no message or prompt field appears.
#[tokio::test]
async fn candidates_exclude_caller_and_carry_only_ids() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let s1 = insert(&server, "cx9-session-aaaa1111");
    let s2 = insert(&server, "cx9-session-bbbb2222");
    let (status, body) = get_json(&client, &format!("{CANDIDATES}?q=cx9-sess&from={}", s1.as_str())).await;
    assert_eq!(status, 200, "{body}");
    let ids: Vec<&str> =
        body["candidates"].as_array().expect("candidates").iter().filter_map(Value::as_str).collect();
    assert!(ids.contains(&s2.as_str()), "other session missing: {ids:?}");
    assert!(!ids.contains(&s1.as_str()), "caller's own session returned: {ids:?}");
    let raw = body.to_string();
    assert!(!raw.contains("\"messages\"") && !raw.contains("\"prompt\""), "message or prompt key: {raw}");
}
