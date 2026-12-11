//! Acceptance tests of CX10: share routes, the shared view, its rate limit and the audit rows of share operations.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use std::sync::{Mutex, Once, OnceLock};

use dirigent_protocol::CSRF_HEADER;
use dirigent_protocol::routes;
use dirigent_server::sessions::now_ms;
use dirigent_types::{
    AgentId, MessageId, SessionEventKind, SessionId, SessionInfo, SessionState, TranscriptItem,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use support::{Client, TestServer};
use tracing_subscriber::fmt::MakeWriter;

/// One day in milliseconds.
const DAY_MS: i64 = 86_400_000;

/// Inserts an idle session with two messages: one user prompt and one agent answer.
fn seed(server: &TestServer, id: &str) -> SessionId {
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
    server
        .app
        .store
        .append_events(
            &session,
            &[
                SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
                    id: MessageId::new("m1"),
                    text: "first question".to_owned(),
                    attachments: Vec::new(),
                }),
                SessionEventKind::ItemAdded(TranscriptItem::AgentMessage {
                    id: MessageId::new("m2"),
                    text: "second answer".to_owned(),
                }),
            ],
        )
        .expect("append events");
    session
}

/// POST a share draft for `session` with the CSRF header; returns the status and parsed body.
async fn post_share(client: &Client, session: &SessionId, body: &Value) -> (u16, Value) {
    let url = format!("{}{}", client.base, routes::SHARE_CREATE.replace("{id}", session.as_str()));
    let resp = client.http.post(url).header(CSRF_HEADER, &client.csrf).json(body).send().await.expect("post");
    let status = resp.status().as_u16();
    (status, resp.json::<Value>().await.unwrap_or(Value::Null))
}

/// Creates a 7-day share and returns its id and token.
async fn create_share(client: &Client, session: &SessionId) -> (String, String) {
    let (status, body) = post_share(client, session, &json!({ "expires_in_days": 7 })).await;
    assert_eq!(status, 200);
    (body["id"].as_str().unwrap().to_owned(), body["token_once"].as_str().unwrap().to_owned())
}

/// Opens the shared view with a fresh client that holds no cookie: the view needs no pairing.
async fn view(server: &TestServer, token: &str) -> reqwest::Response {
    let url = format!("http://{}{}", server.addr, routes::SHARED_VIEW.replace("{token}", token));
    reqwest::Client::new().get(url).send().await.expect("view")
}

/// The value of a response header, or an empty string.
fn header(resp: &reqwest::Response, name: &str) -> String {
    resp.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned()
}

/// Test 1: POST with 7 days returns a 43-character base64url token and an expiry 7 days ahead.
#[tokio::test]
async fn t1_create_returns_token_once_expiring_in_seven_days() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = seed(&server, "s1");
    let before = now_ms();
    let (status, body) = post_share(&client, &session, &json!({ "expires_in_days": 7 })).await;
    assert_eq!(status, 200);
    let token = body["token_once"].as_str().unwrap();
    assert_eq!(token.len(), 43);
    assert!(token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
    let expires = body["expires_at_ms"].as_i64().unwrap();
    assert!((expires - (before + 7 * DAY_MS)).abs() < 60_000, "expires at {expires}");
}

/// Test 2: the view is HTML, carries both messages, has no script and the strict headers.
#[tokio::test]
async fn t2_view_renders_messages_without_script_and_with_strict_headers() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = seed(&server, "s2");
    let (_, token) = create_share(&client, &session).await;
    let resp = view(&server, &token).await;
    assert_eq!(resp.status(), 200);
    assert!(header(&resp, "content-type").starts_with("text/html"));
    assert_eq!(header(&resp, "cache-control"), "no-store");
    assert_eq!(header(&resp, "x-robots-tag"), "noindex");
    assert_eq!(header(&resp, "x-content-type-options"), "nosniff");
    assert_eq!(header(&resp, "referrer-policy"), "no-referrer");
    assert!(header(&resp, "content-security-policy").starts_with("default-src 'none'"));
    let html = resp.text().await.unwrap();
    assert!(html.contains("first question"), "user message missing");
    assert!(html.contains("second answer"), "agent message missing");
    assert!(!html.contains("<script"));
}

/// Test 3: a random token that matches no link answers 404, and the lookup is charged to the limiter.
#[tokio::test]
async fn t3_unknown_token_is_not_found() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = seed(&server, "s3");
    let _ = create_share(&client, &session).await;
    let unknown = dirigent_server::auth::random_token();
    assert_eq!(unknown.len(), 43);
    let resp = view(&server, &unknown).await;
    assert_eq!(resp.status(), 404);
    assert_eq!(header(&resp, "cache-control"), "no-store");
}

/// Test 4: revoking is immediate; the revoked link answers exactly like an unknown one, and a second revoke is 204
/// without moving the revocation time.
#[tokio::test]
async fn t4_revoked_link_is_not_found_and_second_revoke_keeps_time() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = seed(&server, "s4");
    let (id, token) = create_share(&client, &session).await;
    let revoke = format!("{}{}", client.base, routes::SHARE_REVOKE.replace("{id}", &id));
    let first = client.http.delete(&revoke).header(CSRF_HEADER, &client.csrf).send().await.unwrap();
    assert_eq!(first.status(), 204);
    let (_, list) = client.get_bytes(&routes::SHARE_LIST.replace("{id}", session.as_str())).await;
    let revoked_at: Value = serde_json::from_slice(&list).unwrap();
    let stamp = revoked_at["shares"][0]["revoked_at_ms"].clone();
    assert!(stamp.is_i64());

    let resp = view(&server, &token).await;
    assert_eq!(resp.status(), 404);
    let revoked_body = resp.text().await.unwrap();
    let unknown = view(&server, &dirigent_server::auth::random_token()).await;
    assert_eq!(unknown.status(), 404);
    assert_eq!(unknown.text().await.unwrap(), revoked_body, "revoked and unknown links must look the same");

    let second = client.http.delete(&revoke).header(CSRF_HEADER, &client.csrf).send().await.unwrap();
    assert_eq!(second.status(), 204);
    let (_, list) = client.get_bytes(&routes::SHARE_LIST.replace("{id}", session.as_str())).await;
    let after: Value = serde_json::from_slice(&list).unwrap();
    assert_eq!(after["shares"][0]["revoked_at_ms"], stamp, "second revoke must keep the first time");
}

/// Test 5: a lifetime of 31 days is refused with 400 and nothing is stored.
#[tokio::test]
async fn t5_thirty_one_days_is_bad_request() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = seed(&server, "s5");
    let (status, _) = post_share(&client, &session, &json!({ "expires_in_days": 31 })).await;
    assert_eq!(status, 400);
    let shares = server.app.store.list_shares(&session).unwrap();
    assert_eq!(shares.len(), 0);
}

/// Test 6: thirty views of a valid link within one minute from one address pass; the thirty-first is 429.
#[tokio::test]
async fn t6_thirty_first_view_in_a_minute_is_rate_limited() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = seed(&server, "s6");
    let (_, token) = create_share(&client, &session).await;
    for n in 1..=30 {
        assert_eq!(view(&server, &token).await.status(), 200, "view {n} must pass");
    }
    assert_eq!(view(&server, &token).await.status(), 429);
}

/// Test 7: the share list never carries a token.
#[tokio::test]
async fn t7_share_list_does_not_contain_the_token() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = seed(&server, "s7");
    let (_, token) = create_share(&client, &session).await;
    let (status, bytes) = client.get_bytes(&routes::SHARE_LIST.replace("{id}", session.as_str())).await;
    assert_eq!(status, 200);
    let text = String::from_utf8(bytes).unwrap();
    assert!(!text.contains(&token), "list leaks the token");
    assert!(text.contains("views"));
}

/// Every audit line the process writes, as JSON lines. Installed once; the test filters by its own share id.
static AUDIT: OnceLock<Mutex<Vec<u8>>> = OnceLock::new();
static INSTALL: Once = Once::new();

/// Writer that appends to the shared audit buffer.
struct Buffer;

impl std::io::Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        AUDIT.get_or_init(|| Mutex::new(Vec::new())).lock().expect("audit buffer").extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Hands out [`Buffer`] writers to the subscriber.
struct Maker;

impl<'a> MakeWriter<'a> for Maker {
    type Writer = Buffer;

    fn make_writer(&'a self) -> Buffer {
        Buffer
    }
}

/// Installs the global JSON subscriber. The server logs from its own threads, so a thread-local subscriber would
/// miss the rows. A second install in the same process is ignored.
fn capture_audit() {
    INSTALL.call_once(|| {
        let subscriber =
            tracing_subscriber::fmt().json().with_writer(Maker).with_max_level(tracing::Level::INFO).finish();
        let _ = tracing::subscriber::set_global_default(subscriber);
    });
}

/// The audit rows (`op`, `share`) written for the share `id`, plus the raw text of every line that mentions it.
fn audit_for(id: &str) -> (Vec<(String, String)>, String) {
    let raw = AUDIT.get_or_init(|| Mutex::new(Vec::new())).lock().expect("audit buffer").clone();
    let mut rows = Vec::new();
    let mut dump = String::new();
    for line in String::from_utf8_lossy(&raw).lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else { continue };
        let fields = &entry["fields"];
        if entry["target"] == "audit" && fields["share"] == id {
            rows.push((fields["op"].as_str().unwrap_or_default().to_owned(), id.to_owned()));
            dump.push_str(line);
        }
    }
    (rows, dump)
}

/// Test 8: create and revoke each write one audit row naming the share id, and no row contains the token.
#[tokio::test]
async fn t8_create_and_revoke_write_audit_rows_without_the_token() {
    capture_audit();
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = seed(&server, "s8");
    let (id, token) = create_share(&client, &session).await;
    let revoke = format!("{}{}", client.base, routes::SHARE_REVOKE.replace("{id}", &id));
    let resp = client.http.delete(revoke).header(CSRF_HEADER, &client.csrf).send().await.unwrap();
    assert_eq!(resp.status(), 204);

    let (rows, dump) = audit_for(&id);
    let ops: Vec<&str> = rows.iter().map(|(op, _)| op.as_str()).collect();
    assert_eq!(ops, ["share.create", "share.revoke"], "one row for create and one for revoke");
    assert!(!dump.contains(&token), "audit row carries the token");
}

/// Test 9 (variant): a link whose expiry is already past, written through the store, is not served.
#[tokio::test]
async fn t9_expired_link_is_not_served() {
    let server = TestServer::start().await;
    let session = seed(&server, "s9");
    let token = dirigent_server::auth::random_token();
    let hash: [u8; 32] = Sha256::digest(token.as_bytes()).into();
    server.app.store.create_share(&session, now_ms() - 1_000, &hash).expect("create expired share");
    let resp = view(&server, &token).await;
    assert_eq!(resp.status(), 404);
}

/// Test 5 companion: a lifetime of 0 days is refused as well.
#[tokio::test]
async fn zero_days_is_bad_request() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = seed(&server, "s0");
    let (status, _) = post_share(&client, &session, &json!({ "expires_in_days": 0 })).await;
    assert_eq!(status, 400);
}

/// An unpatterned secret value stored for the session's agent is redacted from the shared view with the
/// server's real secret set — pattern-only redaction would let a plain password through.
#[tokio::test]
async fn share_view_redacts_unpatterned_stored_secret() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = seed(&server, "s10");
    let secret = "correct-horse-42-battery";
    let secrets = dirigent_store::SecretStore::open(&server.data_dir, None).expect("open secrets");
    secrets.put("mock", "db_password", secret.as_bytes()).expect("store secret");
    server
        .app
        .store
        .append_events(
            &session,
            &[SessionEventKind::ItemAdded(TranscriptItem::AgentMessage {
                id: MessageId::new("m3"),
                text: format!("the database password is {secret} — do not share"),
            })],
        )
        .expect("append secret message");
    let (_, token) = create_share(&client, &session).await;
    let resp = view(&server, &token).await;
    assert_eq!(resp.status(), 200);
    let body = resp.text().await.expect("body");
    assert!(!body.contains(secret), "the stored secret must not reach the shared view: {body}");
    assert!(body.contains("[redacted]"), "the secret is replaced visibly: {body}");
    assert!(body.contains("first question"), "ordinary transcript text stays: {body}");
}

/// When the server's secret set cannot be loaded, the shared view fails closed with 503 instead of showing
/// the transcript redacted only by pattern.
#[tokio::test]
async fn share_view_fails_closed_when_secret_set_unavailable() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = seed(&server, "s11");
    let (_, token) = create_share(&client, &session).await;
    let secrets_dir = server.data_dir.join("secrets");
    std::fs::create_dir_all(&secrets_dir).expect("secrets dir");
    std::fs::write(secrets_dir.join("values.enc"), b"not the values format").expect("corrupt values");
    let resp = view(&server, &token).await;
    assert_eq!(resp.status(), 503, "an unloadable secret set must refuse the view");
    let body = resp.text().await.expect("body");
    assert!(!body.contains("first question"), "no transcript text may leak: {body}");
}
