//! Acceptance tests of `CS15c`: the automation run history route, the personal agent update and compact routes, the CSRF
//! and pairing checks of those writes, and the push resolver seam (no real DNS lookup in these tests).
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod support;

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;

use dirigent_protocol::routes;
use dirigent_sched::notify::Resolver;
use dirigent_sched::personal::COMPACTION_PROMPT;
use dirigent_types::{AgentBinding, AutomationDraft};
use serde_json::{Value, json};
use support::mock::MockDriver;
use support::{Client, TestOptions, TestServer};

/// Starts a server whose only project root is a fresh temporary folder, with the given options.
async fn setup_with(options: TestOptions) -> (TestServer, Client, String, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tmp");
    let root = std::fs::canonicalize(dir.path()).expect("canonical").to_str().expect("utf8").to_owned();
    let settings = json!({ "general": { "project_roots": [root.clone()] } });
    let options = TestOptions { settings: Some(settings), ..options };
    let server = TestServer::start_with(options).await;
    let client = Client::pair(&server).await;
    (server, client, root, dir)
}

/// A resolver with a fixed answer. Tests never reach the real DNS through it.
struct FixedResolver(Vec<SocketAddr>);

impl Resolver for FixedResolver {
    fn resolve(&self, _host: &str, _port: u16) -> io::Result<Vec<SocketAddr>> {
        Ok(self.0.clone())
    }
}

/// A valid automation draft as JSON, from the shared type so the field names are the real ones.
fn draft(name: &str, cwd: &str) -> Value {
    serde_json::to_value(AutomationDraft {
        id: None,
        name: name.to_owned(),
        prompt: "Check the build.".to_owned(),
        agent: AgentBinding::default(),
        cwd: cwd.to_owned(),
        zone: "Europe/Berlin".to_owned(),
        cron: Some("30 2 * * *".to_owned()),
        enabled: true,
    })
    .expect("draft json")
}

/// GET with the session cookie; answers the status and the parsed body.
async fn get(client: &Client, path: &str) -> (u16, Value) {
    let (status, bytes) = client.get_bytes(path).await;
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// PUT of a JSON body with the cookie and, when `csrf` is set, the CSRF header.
async fn put(client: &Client, path: &str, body: &Value, csrf: bool) -> (u16, Value) {
    let mut request = client.http.put(format!("{}{path}", client.base)).json(body);
    if csrf {
        request = request.header(dirigent_protocol::CSRF_HEADER, &client.csrf);
    }
    let response = request.send().await.expect("put");
    let status = response.status().as_u16();
    (status, response.json::<Value>().await.unwrap_or(Value::Null))
}

/// POST of a JSON body with the cookie and, when `csrf` is set, the CSRF header. Answers the status.
async fn post_status(client: &Client, path: &str, body: &Value, csrf: bool) -> u16 {
    let mut request = client.http.post(format!("{}{path}", client.base)).json(body);
    if csrf {
        request = request.header(dirigent_protocol::CSRF_HEADER, &client.csrf);
    }
    request.send().await.expect("post").status().as_u16()
}

/// Creates a personal agent with the mock brain and answers its id.
async fn create_agent(client: &Client, persona: &str) -> String {
    let body = json!({
        "name": "Helper",
        "persona": persona,
        "rules": "Be brief.\nAnswer in English.",
        "brain": { "agentId": "mock", "profile": null },
    });
    let (status, created) = client.post_json(routes::PERSONAL_CREATE, &body).await;
    assert_eq!(status, 200, "{created}");
    created["id"].as_str().expect("id").to_owned()
}

/// Test 1: a manual run shows in the run history; paging bounds are typed 400s; an unknown automation is 404.
#[tokio::test]
async fn t01_runs_list_after_manual_run_with_paging_and_unknown_404() {
    let (_server, client, root, _dir) = setup_with(TestOptions::default()).await;
    let (_, created) = client.post_json(routes::AUTOMATIONS, &draft("Runs", &root)).await;
    let id = created["id"].as_str().expect("id").to_owned();
    let (status, started) = client.post_json(&routes::AUTOMATION_RUN.replace("{id}", &id), &json!({})).await;
    assert_eq!(status, 200, "{started}");
    let run_id = started["runId"].as_str().expect("run id").to_owned();

    let runs_path = routes::AUTOMATION_RUNS.replace("{id}", &id);
    let (status, page) = get(&client, &format!("{runs_path}?limit=1")).await;
    assert_eq!(status, 200, "{page}");
    let items = page["items"].as_array().expect("items");
    assert_eq!(items.len(), 1, "{page}");
    assert_eq!(items[0]["id"], run_id);
    assert_eq!(items[0]["automationId"], id);
    assert!(page["nextCursor"].is_null(), "one run, no next page: {page}");

    let (status, _) = get(&client, &format!("{runs_path}?limit=0")).await;
    assert_eq!(status, 400, "limit 0 is refused");
    let (status, _) = get(&client, &format!("{runs_path}?limit=101")).await;
    assert_eq!(status, 400, "limit 101 is refused");

    let missing = routes::AUTOMATION_RUNS.replace("{id}", "no-such-automation");
    let (status, body) = get(&client, &missing).await;
    assert_eq!(status, 404, "{body}");
}

/// Test 2: a personal update is visible in the next read; the timeline and the name are kept.
#[tokio::test]
async fn t02_personal_update_then_get_shows_the_change() {
    let (_server, client, _root, _dir) = setup_with(TestOptions::default()).await;
    let id = create_agent(&client, "Old persona.").await;
    let body = json!({
        "id": id,
        "persona": "New persona.",
        "rules": "Only short answers.",
        "brain": { "agentId": "mock", "profile": "work" },
    });
    let (status, updated) = put(&client, routes::PERSONAL, &body, true).await;
    assert_eq!(status, 200, "{updated}");
    assert_eq!(updated["persona"], "New persona.");
    assert_eq!(updated["name"], "Helper");

    let (status, agent) = get(&client, &routes::PERSONAL_AGENT.replace("{id}", &id)).await;
    assert_eq!(status, 200);
    assert_eq!(agent["persona"], "New persona.");
    assert_eq!(agent["rules"], "Only short answers.");
    assert_eq!(agent["brain"]["profile"], "work");
}

/// Test 3: an oversize persona is refused with 400 and the stored persona is unchanged.
#[tokio::test]
async fn t03_personal_update_refuses_oversize_persona() {
    let (_server, client, _root, _dir) = setup_with(TestOptions::default()).await;
    let id = create_agent(&client, "Kept persona.").await;
    let body = json!({
        "id": id,
        "persona": "x".repeat(4_001),
        "rules": "",
        "brain": { "agentId": "mock", "profile": null },
    });
    let (status, refused) = put(&client, routes::PERSONAL, &body, true).await;
    assert_eq!(status, 400, "{refused}");
    let (_, agent) = get(&client, &routes::PERSONAL_AGENT.replace("{id}", &id)).await;
    assert_eq!(agent["persona"], "Kept persona.");
}

/// Test 4: compact calls the brain once with the fixed compaction prompt and answers the summary entry.
#[tokio::test]
async fn t04_compact_route_is_recorded_by_the_fake_driver() {
    let driver = MockDriver::new("mock", true);
    let starts = driver.starts();
    let prompts = driver.prompts();
    let agents = vec![driver.arc()];
    let (_server, client, _root, _dir) =
        setup_with(TestOptions { agents: Some(agents), ..TestOptions::default() }).await;
    let id = create_agent(&client, "Compact me.").await;

    let (status, entry) = client.post_json(routes::PERSONAL_COMPACT, &json!({ "agentId": id })).await;
    assert_eq!(status, 200, "{entry}");
    assert_eq!(entry["kind"], "summary");
    assert_eq!(entry["agentId"], id);
    assert_eq!(starts.snapshot().len(), 1, "one brain session started");
    let sent: Vec<String> = prompts.snapshot().into_iter().map(|p| p.text).collect();
    assert_eq!(sent, vec![COMPACTION_PROMPT.to_owned()], "the fixed compaction prompt was sent");
}

/// Test 5: every write refuses an unpaired caller with 401 and a caller without the CSRF header with 403.
#[tokio::test]
async fn t05_personal_writes_need_pairing_and_csrf() {
    let (server, client, _root, _dir) = setup_with(TestOptions::default()).await;
    let id = create_agent(&client, "Guarded.").await;
    let update = json!({
        "id": id,
        "persona": "Changed.",
        "rules": "",
        "brain": { "agentId": "mock", "profile": null },
    });
    let compact = json!({ "agentId": id });

    let unpaired = reqwest::Client::new();
    let put_unpaired =
        unpaired.put(format!("http://{}{}", server.addr, routes::PERSONAL)).json(&update).send();
    assert_eq!(put_unpaired.await.expect("put").status().as_u16(), 401, "PUT without a session");
    let compact_unpaired =
        unpaired.post(format!("http://{}{}", server.addr, routes::PERSONAL_COMPACT)).json(&compact);
    assert_eq!(
        compact_unpaired.send().await.expect("post").status().as_u16(),
        401,
        "compact without a session"
    );

    let (status, _) = put(&client, routes::PERSONAL, &update, false).await;
    assert_eq!(status, 403, "PUT without the CSRF header");
    assert_eq!(
        post_status(&client, routes::PERSONAL_COMPACT, &compact, false).await,
        403,
        "compact without CSRF"
    );
    let (_, agent) = get(&client, &routes::PERSONAL_AGENT.replace("{id}", &id)).await;
    assert_eq!(agent["persona"], "Guarded.", "a refused update changes nothing");
}

/// Test 6: push subscribe through a fake resolver with a public address works; a private one is refused with 400.
#[tokio::test]
async fn t06_push_subscribe_uses_the_resolver_seam() {
    let public: SocketAddr = "93.184.216.34:443".parse().expect("addr");
    let private: SocketAddr = "10.0.0.5:443".parse().expect("addr");
    let body = |endpoint: &str| json!({ "endpoint": endpoint, "p256dh": "AAAA", "auth": "AAAA" });

    let options = TestOptions::default().with_resolver(Arc::new(FixedResolver(vec![public])));
    let (_server, client, _root, _dir) = setup_with(options).await;
    let (status, created) =
        client.post_json(routes::PUSH_SUBSCRIPTIONS, &body("https://push.example.test/ok")).await;
    assert_eq!(status, 201, "{created}");
    assert!(created["id"].is_string());

    let options = TestOptions::default().with_resolver(Arc::new(FixedResolver(vec![private])));
    let (_server, client, _root, _dir) = setup_with(options).await;
    let (status, refused) =
        client.post_json(routes::PUSH_SUBSCRIPTIONS, &body("https://push.example.test/private")).await;
    assert_eq!(status, 400, "{refused}");
    assert_eq!(refused["error"]["code"], "unsafe_endpoint");
}

/// Test 7: a stored subscription is listed with its id and endpoint, and its keys are not listed.
#[tokio::test]
async fn t07_push_list_shows_id_and_endpoint_without_keys() {
    let public: SocketAddr = "93.184.216.34:443".parse().expect("addr");
    let options = TestOptions::default().with_resolver(Arc::new(FixedResolver(vec![public])));
    let (_server, client, _root, _dir) = setup_with(options).await;
    let endpoint = "https://push.example.test/listed";
    let body = json!({ "endpoint": endpoint, "p256dh": "AAAA", "auth": "AAAA" });
    let (status, created) = client.post_json(routes::PUSH_SUBSCRIPTIONS, &body).await;
    assert_eq!(status, 201, "{created}");
    let id = created["id"].as_str().expect("id").to_owned();

    let (status, listed) = get(&client, routes::PUSH_SUBSCRIPTIONS).await;
    assert_eq!(status, 200, "{listed}");
    let items = listed["subscriptions"].as_array().expect("array");
    assert_eq!(items.len(), 1, "{listed}");
    assert_eq!(items[0]["id"], id.as_str());
    assert_eq!(items[0]["endpoint"], endpoint);
    assert!(items[0].get("p256dh").is_none(), "keys must not be listed: {listed}");
    assert!(items[0].get("auth").is_none(), "keys must not be listed: {listed}");
}
