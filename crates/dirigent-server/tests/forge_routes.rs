//! Acceptance tests of PI11: the forge routes, the token set and the forge state. The forge is never reached over the
//! network: `FORGE_ADD` checks the address with a fixed resolver, and the merge route is refused before any request.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use std::net::IpAddr;
use std::sync::Arc;

use dirigent_forge::base_url::Resolver;
use dirigent_protocol::routes;
use dirigent_server::forge::SystemResolver;
use serde_json::{Value, json};
use support::{Client, TestServer};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Answers every host with one fixed address, so the tests never depend on DNS.
struct FixedResolver(IpAddr);

impl Resolver for FixedResolver {
    fn resolve(&self, _host: &str, _port: u16) -> Result<Vec<IpAddr>, std::io::Error> {
        Ok(vec![self.0])
    }
}

/// A forge configuration as the browser sends it (no token field).
fn forge_cfg(id: &str, base_url: &str) -> Value {
    json!({
        "id": id,
        "kind": "git_hub",
        "base_url": base_url,
        "allow_private_hosts": [],
        "allow_insecure_loopback": false,
        "max_pages": 10,
        "has_token": false
    })
}

/// Adds a forge through the route, with a public address for its host.
async fn add_forge(server: &TestServer, client: &Client, id: &str) {
    server.app.forge.set_resolver(Arc::new(FixedResolver(IpAddr::from([8, 8, 8, 8]))));
    let (status, body) = client
        .post_json(routes::FORGE_ADD, &json!({ "forge": forge_cfg(id, "https://gitea.example.org/") }))
        .await;
    assert_eq!(status, 200, "adding a forge with a public address must succeed: {body}");
}

/// Test 1: a loopback address is blocked; a public one is accepted with the fixed resolver.
#[tokio::test]
async fn t1_add_blocks_loopback_and_accepts_public_address() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, body) = client
        .post_json(routes::FORGE_ADD, &json!({ "forge": forge_cfg("blocked", "https://127.0.0.1/") }))
        .await;
    assert_eq!(status, 422, "loopback must be refused: {body}");
    add_forge(&server, &client, "allowed").await;
}

/// Test 2: the token is stored in the secret scope; the response shows only the hint; the token string appears in
/// no response body and no account row.
#[tokio::test]
async fn t2_token_set_answers_hint_and_never_echoes_the_token() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    add_forge(&server, &client, "gitea").await;
    let token = "test-token-0000";
    let (status, body) =
        client.post_json(routes::FORGE_TOKEN_SET, &json!({ "id": "gitea", "token": token })).await;
    assert_eq!(status, 200);
    assert_eq!(body, json!({ "has_token": true, "hint": "…0000" }));
    assert!(!body.to_string().contains(token));
    let rows = format!("{:?}", server.app.store.forge_accounts().list().unwrap());
    assert!(!rows.contains(token), "the account row must not hold the token");
}

/// Test 3: the list reports `has_token` and has no key named `token` anywhere in the JSON.
#[tokio::test]
async fn t3_list_reports_has_token_without_a_token_key() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    add_forge(&server, &client, "gitea").await;
    client.post_json(routes::FORGE_TOKEN_SET, &json!({ "id": "gitea", "token": "test-token-0000" })).await;
    let resp = client.http.get(url_of(&client, routes::FORGE_LIST)).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["forges"][0]["has_token"], json!(true));
    assert!(!contains_key(&body, "token"), "no key named token may appear: {body}");
}

/// Starts a loopback HTTP stub that answers every request with `status` and `body`. It reads each request in full, so the
/// client never sees a reset. Returns its address.
async fn spawn_stub(status: u16, body: &'static str) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else { return };
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if socket.read(&mut byte).await.unwrap_or(0) == 0 {
                        return;
                    }
                    head.push(byte[0]);
                }
                let text = String::from_utf8_lossy(&head).to_ascii_lowercase();
                let length = text
                    .lines()
                    .find_map(|line| {
                        line.strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                let mut rest = vec![0u8; length];
                let _ = socket.read_exact(&mut rest).await;
                let reply = format!(
                    "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    addr
}

/// Test 5, last part: with the CSRF header and `confirm: true` the merge goes to the forge and the stub's outcome comes
/// back. The forge is a loopback stub, reached through the operator's insecure-loopback exception.
#[tokio::test]
async fn t5_merge_with_csrf_and_confirm_returns_the_stub_outcome() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let stub = spawn_stub(200, r#"{"merged":true,"message":"merged by the stub"}"#).await;
    let base = format!("http://{stub}/");
    let mut cfg = forge_cfg("local", &base);
    cfg["allow_insecure_loopback"] = json!(true);
    let (status, body) = client.post_json(routes::FORGE_ADD, &json!({ "forge": cfg })).await;
    assert_eq!(status, 200, "a loopback stub with the insecure exception must be accepted: {body}");
    let call = json!({
        "item": { "forge": "local", "owner": "o", "repo": "r", "kind": "pull", "number": 1 },
        "method": "merge",
        "confirm": true
    });
    let (status, body) = client.post_json(routes::FORGE_MERGE, &call).await;
    assert_eq!(status, 200, "a confirmed merge must reach the stub: {body}");
    assert_eq!(body["merged"], json!(true));
    assert_eq!(body["message"], json!("merged by the stub"));
}

/// Test 4 (upstream half): a 401 from the forge becomes an empty 401 for the browser; the forge's own text, which may
/// echo the credential, never reaches the response.
#[tokio::test]
async fn t4_upstream_401_is_an_empty_401() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let stub = spawn_stub(401, r#"{"message":"bad credentials test-token-0000"}"#).await;
    let base = format!("http://{stub}/");
    let mut cfg = forge_cfg("local", &base);
    cfg["allow_insecure_loopback"] = json!(true);
    let (status, body) = client.post_json(routes::FORGE_ADD, &json!({ "forge": cfg })).await;
    assert_eq!(status, 200, "{body}");
    let resp = client
        .http
        .post(url_of(&client, routes::FORGE_ISSUES))
        .header(dirigent_protocol::CSRF_HEADER, &client.csrf)
        .json(&json!({ "forge": "local", "owner": "o", "repo": "r" }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 401, "an upstream 401 stays a 401");
    let text = resp.text().await.unwrap();
    assert!(text.is_empty(), "the 401 body must be empty, got {text:?}");
}

fn url_of(client: &Client, path: &str) -> String {
    format!("{}{path}", client.base)
}

/// Walks the JSON tree and reports whether any object key equals `name`.
fn contains_key(value: &Value, name: &str) -> bool {
    match value {
        Value::Object(map) => map.iter().any(|(k, v)| k == name || contains_key(v, name)),
        Value::Array(items) => items.iter().any(|v| contains_key(v, name)),
        _ => false,
    }
}

/// Test 5: a merge without the CSRF header is 403; without `confirm` it is 400.
#[tokio::test]
async fn t5_merge_needs_csrf_and_confirm() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    add_forge(&server, &client, "gitea").await;
    let call = json!({
        "item": { "forge": "gitea", "owner": "o", "repo": "r", "kind": "pull", "number": 1 },
        "method": "merge"
    });
    let resp = client.http.post(url_of(&client, routes::FORGE_MERGE)).json(&call).send().await.unwrap();
    assert_eq!(resp.status(), 403, "no CSRF header must be refused");
    let mut without_confirm = call.clone();
    without_confirm["confirm"] = json!(false);
    let (status, _) = client.post_json(routes::FORGE_MERGE, &without_confirm).await;
    assert_eq!(status, 400);
}

/// The system resolver is reachable from the server crate (the production seam).
#[test]
fn system_resolver_resolves_localhost() {
    let addrs = SystemResolver.resolve("localhost", 80).unwrap();
    assert_ne!(addrs.len(), 0);
}
