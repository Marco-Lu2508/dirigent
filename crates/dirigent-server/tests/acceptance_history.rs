//! HI-H22 acceptance tests: the history routes, `HistoryChanged` and Dirigent's own sessions, on a synthetic
//! Claude Code store copied into a temporary directory. `HISTORY_OPEN` (test 9) and the benchmark (test 8) belong to
//! HI-H22b and the bench task.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, clippy::cast_possible_truncation)]
mod support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use dirigent_history::{SessionKey, SourceEnv, SourceRegistry};
use dirigent_protocol::routes;
use serde_json::{Value, json};
use support::ws::{Events, FRAME_WAIT};
use support::{Client, TestOptions, TestServer};

const BASIC: &str = "0b9a1c2e-1111-4a5b-8c9d-000000000001";
const EDGE: &str = "0b9a1c2e-2222-4a5b-8c9d-000000000002";
const MINIMAL: &str = "0b9a1c2e-3333-4a5b-8c9d-000000000003";

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A server whose history reads a copy of the Claude fixtures; the store is `<home>/claude/projects`.
struct Fixture {
    server: TestServer,
    client: Client,
    home: tempfile::TempDir,
}

impl Fixture {
    fn projects(&self) -> PathBuf {
        self.home.path().join("claude").join("projects")
    }
}

async fn start(populated: bool) -> Fixture {
    start_with(populated, |_| {}).await
}

/// Like [`start`], after `prepare` changed the copied store (given `<home>/claude/projects`).
async fn start_with(populated: bool, prepare: impl FnOnce(&Path)) -> Fixture {
    let home = tempfile::tempdir().unwrap();
    let claude = home.path().join("claude");
    std::fs::create_dir_all(&claude).unwrap();
    if populated {
        let fixtures =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../dirigent-history/tests/fixtures/claude/projects");
        copy_dir(&fixtures, &claude.join("projects"));
    }
    prepare(&claude.join("projects"));
    let env =
        SourceEnv::new(Some(home.path().to_path_buf())).with_var("CLAUDE_CONFIG_DIR", claude.as_os_str());
    let options = TestOptions {
        configure: Some(Box::new(move |config| {
            config.history_enabled = true;
            config.history_env = Some(env);
        })),
        ..TestOptions::default()
    };
    let server = TestServer::start_with(options).await;
    let client = Client::pair(&server).await;
    assert!(wait_idle(&server).await, "the first scan must finish");
    Fixture { server, client, home }
}

async fn wait_idle(server: &TestServer) -> bool {
    let history = std::sync::Arc::clone(&server.history);
    tokio::task::spawn_blocking(move || history.wait_idle(Duration::from_secs(30))).await.unwrap()
}

fn key(id: &str) -> String {
    format!("claude-code:{id}")
}

/// What the Claude source itself reads from the fixture store.
fn direct_load(projects: &Path, id: &str) -> dirigent_history::LoadedSession {
    let env = SourceEnv::new(None).with_var("CLAUDE_CONFIG_DIR", projects.parent().unwrap().as_os_str());
    let registry = SourceRegistry::with_builtin_sources(&env);
    let source = registry.get(&"claude-code".into()).expect("claude source");
    let entry =
        source.scan().unwrap().into_iter().find(|e| e.location.path.to_string_lossy().contains(id)).unwrap();
    source.load(&entry.location).unwrap()
}

#[tokio::test]
async fn h22_1_list_returns_the_fixture_sessions_newest_first() {
    let f = start(true).await;
    let (status, body) = f.client.post_json(routes::HISTORY_LIST, &json!({})).await;
    assert_eq!(status, 200, "{body}");
    let sessions = body["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 3, "{body}");
    let times: Vec<i64> = sessions.iter().map(|s| s["updated_at_ms"].as_i64().unwrap()).collect();
    assert!(times.windows(2).all(|w| w[0] >= w[1]), "newest first: {times:?}");
    let basic = sessions.iter().find(|s| s["key"] == key(BASIC)).expect("basic session");
    let loaded = direct_load(&f.projects(), BASIC);
    assert_eq!(basic["agent_id"], "claude-code");
    assert_eq!(basic["native_id"], BASIC);
    assert_eq!(basic["cwd"], "/home/dev/demo");
    assert_eq!(basic["title"], json!(loaded.meta.title));
    assert_eq!(basic["created_at_ms"], loaded.meta.created_at_ms);
    assert_eq!(basic["updated_at_ms"], loaded.meta.updated_at_ms);
    assert_eq!(basic["message_count"], loaded.meta.message_count);
    assert_eq!(basic["usage"], serde_json::to_value(loaded.meta.usage).unwrap());
    assert_eq!(basic["models"], json!(loaded.meta.models));
    assert!(basic["project"].is_string(), "project is derived from the cwd: {basic}");
    // Paging: two pages of limit 2 give the three sessions without repeats.
    let (_, first) = f.client.post_json(routes::HISTORY_LIST, &json!({ "limit": 2 })).await;
    let cursor = first["next_cursor"].as_str().expect("cursor").to_owned();
    let (_, second) =
        f.client.post_json(routes::HISTORY_LIST, &json!({ "limit": 2, "cursor": cursor })).await;
    assert_eq!(first["sessions"].as_array().unwrap().len(), 2);
    assert_eq!(second["sessions"].as_array().unwrap().len(), 1);
    assert!(second["next_cursor"].is_null());
    // Bad limits and cursors are rejected.
    for body in [json!({ "limit": 0 }), json!({ "limit": 501 }), json!({ "cursor": "nonsense" })] {
        assert_eq!(f.client.post_json(routes::HISTORY_LIST, &body).await.0, 400, "{body}");
    }
}

#[tokio::test]
async fn h22_2_search_returns_snippets_and_the_agent_filter_narrows() {
    let f = start(true).await;
    let (status, body) = f.client.post_json(routes::HISTORY_SEARCH, &json!({ "query": "README" })).await;
    assert_eq!(status, 200, "{body}");
    let hits = body["hits"].as_array().unwrap();
    assert!(!hits.is_empty(), "{body}");
    assert!(hits.iter().any(|h| h["session"]["key"] == key(BASIC)), "{body}");
    let hit = hits.iter().find(|h| !h["snippet"].is_null()).expect("a hit with a snippet");
    let text = hit["snippet"]["text"].as_str().unwrap();
    let range = hit["snippet"]["highlights"][0].as_array().expect("a highlight range");
    let (from, to) = (range[0].as_u64().unwrap() as usize, range[1].as_u64().unwrap() as usize);
    assert!(text[from..to].eq_ignore_ascii_case("readme"), "{text:?} {from}..{to}");
    // The filter narrows: no other agent has the session; a claude-only filter keeps it.
    let other = json!({ "query": "README", "filter": { "agents": ["codex"] } });
    assert_eq!(
        f.client.post_json(routes::HISTORY_SEARCH, &other).await.1["hits"].as_array().unwrap().len(),
        0
    );
    let same = json!({ "query": "README", "filter": { "agents": ["claude-code"] } });
    assert_eq!(f.client.post_json(routes::HISTORY_SEARCH, &same).await.1["hits"], body["hits"]);
    // Limits.
    let long = "x".repeat(513);
    assert_eq!(f.client.post_json(routes::HISTORY_SEARCH, &json!({ "query": long })).await.0, 400);
    assert_eq!(
        f.client.post_json(routes::HISTORY_SEARCH, &json!({ "query": "a", "limit": 101 })).await.0,
        400
    );
}

#[tokio::test]
async fn h22_3_transcript_matches_the_source_and_refuses_unknown_and_path_keys() {
    let f = start(true).await;
    let (status, body) = f.client.post_json(routes::HISTORY_TRANSCRIPT, &json!({ "key": key(BASIC) })).await;
    assert_eq!(status, 200, "{body}");
    let loaded = direct_load(&f.projects(), BASIC);
    assert_eq!(body["items"], serde_json::to_value(&loaded.transcript.items).unwrap());
    assert_eq!(body["items"][0]["text"], "Please read the README and summarise it.");
    assert_eq!(body["items"].as_array().unwrap().len(), 8.max(loaded.transcript.items.len()));
    assert_eq!(body["skipped_lines"], 0);
    assert_eq!(body["session"]["key"], key(BASIC));
    let missing = key("0b9a1c2e-9999-4a5b-8c9d-000000000099");
    assert_eq!(f.client.post_json(routes::HISTORY_TRANSCRIPT, &json!({ "key": missing })).await.0, 404);
    // A key that names a path reads nothing: 404, even when a file exists there.
    let secret = f.home.path().join("secret.jsonl");
    std::fs::write(&secret, "{\"type\":\"user\"}\n").unwrap();
    for bad in [
        "claude-code:../../etc/passwd",
        "claude-code:../../secret",
        &format!("claude-code:{}", secret.display()),
    ] {
        let (status, body) = f.client.post_json(routes::HISTORY_TRANSCRIPT, &json!({ "key": bad })).await;
        assert_eq!(status, 404, "{bad}: {body}");
    }
    assert_eq!(f.client.post_json(routes::HISTORY_TRANSCRIPT, &json!({ "key": "no-colon" })).await.0, 400);
}

#[tokio::test]
async fn h22_4_status_lists_the_claude_source() {
    let f = start(true).await;
    let (status, body) = f.client.post_json(routes::HISTORY_STATUS, &json!({})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["disabled"], false);
    let claude =
        body["sources"].as_array().unwrap().iter().find(|s| s["agent_id"] == "claude-code").expect("claude");
    assert_eq!(claude["sessions"], 3, "{body}");
    assert_eq!(claude["watching"], true, "{body}");
    assert!(claude["roots"][0].as_str().unwrap().contains("claude"), "{body}");
    assert!(body["revision"].as_u64().unwrap() > 0);
    assert!(body["progress"].is_null());
}

#[tokio::test]
async fn h22_5_a_websocket_client_receives_history_changed() {
    let f = start(true).await;
    let (_, before) = f.client.post_json(routes::HISTORY_STATUS, &json!({})).await;
    let revision = before["revision"].as_u64().unwrap();
    let mut events = Events::open(&f.server, None).await;
    let file = f.projects().join("-home-dev-demo").join(format!("{MINIMAL}.jsonl"));
    assert!(
        file.exists() || f.projects().join("-home-dev-other-proj").join(format!("{MINIMAL}.jsonl")).exists()
    );
    let file = f.projects().join("-home-dev-other-proj").join(format!("{MINIMAL}.jsonl"));
    let mut text = std::fs::read_to_string(&file).unwrap();
    text.push_str("{\"type\":\"user\",\"uuid\":\"u-new\",\"sessionId\":\"0b9a1c2e-3333-4a5b-8c9d-000000000003\",\"timestamp\":\"2030-01-01T00:00:00Z\",\"cwd\":\"/home/dev/other-proj\",\"message\":{\"role\":\"user\",\"content\":\"zebrafish appended later\"}}\n");
    std::fs::write(&file, text).unwrap();
    let frame = events
        .wait_for(
            "HistoryChanged with a higher revision",
            |m| {
                m["type"] == "global"
                    && m["event"]["type"] == "history_changed"
                    && m["event"]["data"]["revision"].as_u64() > Some(revision)
            },
            Duration::from_secs(20),
        )
        .await;
    assert!(frame["seq"].as_u64().unwrap() > 0);
    assert!(wait_idle(&f.server).await);
    let (_, found) = f.client.post_json(routes::HISTORY_SEARCH, &json!({ "query": "zebrafish" })).await;
    assert_eq!(found["hits"][0]["session"]["key"], key(MINIMAL), "{found}");
}

#[tokio::test]
async fn h22_6_a_dirigent_session_appears_after_its_turn() {
    let f = start(false).await;
    let (status, created) = f.client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
    assert_eq!(status, 200);
    let id = created["id"].as_str().unwrap().to_owned();
    let (status, _) =
        f.client.post_json(routes::PROMPT, &json!({ "session_id": id, "text": "quokka question" })).await;
    assert_eq!(status, 200);
    let listed = wait_until(|| async {
        let (_, body) = f.client.post_json(routes::HISTORY_LIST, &json!({})).await;
        body["sessions"].as_array()?.iter().find(|s| s["dirigent_session"] == id).cloned()
    })
    .await;
    assert_eq!(listed["agent_id"], "mock");
    assert!(listed["message_count"].as_u64().unwrap() >= 2, "{listed}");
    let found = wait_until(|| async {
        let (_, body) = f.client.post_json(routes::HISTORY_SEARCH, &json!({ "query": "quokka" })).await;
        body["hits"].as_array()?.first().cloned()
    })
    .await;
    assert_eq!(found["session"]["dirigent_session"], id);
    // History entries are listed and searched, not opened as sessions: a Dirigent-only entry has no store to read.
    let key = listed["key"].as_str().unwrap();
    assert_eq!(f.client.post_json(routes::HISTORY_TRANSCRIPT, &json!({ "key": key })).await.0, 404);
}

async fn wait_until<F, Fut>(mut probe: F) -> Value
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<Value>>,
{
    let deadline = std::time::Instant::now() + FRAME_WAIT * 2;
    loop {
        if let Some(value) = probe().await {
            return value;
        }
        assert!(std::time::Instant::now() < deadline, "condition not reached in time");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn h22_7_every_history_route_needs_the_token() {
    let f = start(true).await;
    let http = reqwest::Client::new();
    for route in [
        routes::HISTORY_LIST,
        routes::HISTORY_SEARCH,
        routes::HISTORY_TRANSCRIPT,
        routes::HISTORY_STATUS,
        routes::HISTORY_REFRESH,
    ] {
        let resp = http.post(f.server.url(route)).json(&json!({})).send().await.unwrap();
        assert_eq!(resp.status(), 401, "{route}");
    }
}

#[tokio::test]
async fn h22_8_disabled_history_reports_it_and_answers_empty() {
    let server = TestServer::start().await; // history is off in the default test server
    let client = Client::pair(&server).await;
    let (_, status) = client.post_json(routes::HISTORY_STATUS, &json!({})).await;
    assert_eq!(status["disabled"], true, "{status}");
    assert_eq!(status["sources"].as_array().unwrap().len(), 0);
    let (code, list) = client.post_json(routes::HISTORY_LIST, &json!({})).await;
    assert_eq!((code, list["sessions"].as_array().unwrap().len()), (200, 0));
    let (_, hits) = client.post_json(routes::HISTORY_SEARCH, &json!({ "query": "anything" })).await;
    assert_eq!(hits["hits"].as_array().unwrap().len(), 0);
    assert_eq!(client.post_json(routes::HISTORY_REFRESH, &json!({})).await.0, 200);
    // A Dirigent turn leaves nothing behind either.
    let (_, created) = client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
    client.post_json(routes::PROMPT, &json!({ "session_id": created["id"], "text": "hello" })).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (_, list) = client.post_json(routes::HISTORY_LIST, &json!({})).await;
    assert_eq!(list["sessions"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn h22_9_refresh_picks_up_a_new_file() {
    let f = start(false).await;
    let (_, list) = f.client.post_json(routes::HISTORY_LIST, &json!({})).await;
    assert_eq!(list["sessions"].as_array().unwrap().len(), 0);
    let fixtures =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../dirigent-history/tests/fixtures/claude/projects");
    copy_dir(&fixtures, &f.projects());
    let (status, ack) =
        f.client.post_json(routes::HISTORY_REFRESH, &json!({ "agent_id": "claude-code" })).await;
    assert_eq!((status, &ack["ok"]), (200, &json!(true)));
    let found = wait_until(|| async {
        let (_, body) = f.client.post_json(routes::HISTORY_LIST, &json!({})).await;
        (body["sessions"].as_array()?.len() == 3).then(|| body.clone())
    })
    .await;
    assert!(found["sessions"].as_array().unwrap().iter().any(|s| s["key"] == key(EDGE)));
    let _ = SessionKey::new("claude-code", BASIC);
}

#[tokio::test]
async fn h22_10_status_reports_failed_entries_and_the_last_scan() {
    // A session file the server cannot read is a failed entry of its source, not a missing one.
    let unreadable = |projects: &Path| {
        let dir = projects.join("-home-dev-broken");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("0b9a1c2e-4444-4a5b-8c9d-000000000004.jsonl");
        std::fs::write(&file, "{}\n").unwrap();
        std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
    };
    let f = start_with(true, unreadable).await;
    let (_, body) = f.client.post_json(routes::HISTORY_STATUS, &json!({})).await;
    let claude =
        body["sources"].as_array().unwrap().iter().find(|s| s["agent_id"] == "claude-code").expect("claude");
    assert_eq!(claude["failed"], 1, "{body}");
    assert_eq!(claude["sessions"], 3, "{body}");
    let scanned = claude["last_scan_ms"].as_i64().expect("a completed scan has a time");
    assert!(scanned > 1_700_000_000_000, "{body}");
    // A clean store reports no failure.
    let clean = start(true).await;
    let (_, body) = clean.client.post_json(routes::HISTORY_STATUS, &json!({})).await;
    let claude =
        body["sources"].as_array().unwrap().iter().find(|s| s["agent_id"] == "claude-code").expect("claude");
    assert_eq!(claude["failed"], 0, "{body}");
}

#[tokio::test]
async fn h22_11_a_burst_of_turns_ends_in_one_delayed_feed_with_every_message() {
    let f = start(false).await;
    let (_, created) = f.client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock" })).await;
    let id = created["id"].as_str().unwrap().to_owned();
    for text in ["first burst", "second burst", "third burst"] {
        // A prompt while the previous turn runs is refused (409); the mock's turns end within milliseconds.
        let mut sent = false;
        for _ in 0..3000 {
            let body = json!({ "session_id": id, "text": text });
            if f.client.post_json(routes::PROMPT, &body).await.0 == 200 {
                sent = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(sent, "the prompt was never accepted");
    }
    // Three turns ended inside the two-second window; the trailing feed carries all six messages.
    let listed = wait_until(|| async {
        let (_, body) = f.client.post_json(routes::HISTORY_LIST, &json!({})).await;
        body["sessions"]
            .as_array()?
            .iter()
            .find(|s| s["dirigent_session"] == id && s["message_count"] == 6)
            .cloned()
    })
    .await;
    assert_eq!(listed["agent_id"], "mock");
}
