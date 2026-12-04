//! CAT-14 acceptance tests: the catalog HTTP API on the real server, in process on loopback. No network, no real
//! agent binaries, synthetic data only. Each test starts its own server with a temporary data directory.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, missing_docs)]

use std::net::SocketAddr;

use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_server::app::{AppState, build_app};
use dirigent_server::catalog::CatalogOptions;
use dirigent_server::config::ServerConfig;
use dirigent_server::startup::ensure_access_token;
use dirigent_store::Store;
use serde_json::{Value, json};

/// Access token of the test server. Not a secret: the server listens on loopback for this test only.
const TOKEN: &str = "catalog-api-test-token-16+";

/// A running server and a paired client (cookie and CSRF token).
struct Harness {
    base: String,
    http: reqwest::Client,
    csrf: String,
    _dir: tempfile::TempDir,
    _serve: tokio::task::JoinHandle<()>,
}

/// Starts the app with the catalog. `allow_custom` sets `agents.allow_custom` when given.
async fn start(allow_custom: Option<bool>) -> Harness {
    let dir = tempfile::tempdir().expect("tempdir");
    let data_dir = dir.path().join("data");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    let mut config = ServerConfig::new(data_dir);
    config.listen = SocketAddr::from(([127, 0, 0, 1], 0));
    config.access_token = Some(TOKEN.to_owned());
    let store = Store::open(&config.database_path()).expect("store");
    ensure_access_token(&store, &config).expect("token");
    if let Some(value) = allow_custom {
        store.set_setting("agents.allow_custom", &json!(value)).expect("setting");
    }
    // Unreachable registry: no test here calls the network.
    let options = CatalogOptions {
        registry_url: Some("http://127.0.0.1:9/registry.json".to_owned()),
        ..CatalogOptions::default()
    };
    let app = build_app(AppState::new_with_catalog(config, store, Vec::new(), options));
    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let serve = tokio::spawn(async move {
        let _ = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await;
    });
    let base = format!("http://{addr}");
    let http = reqwest::Client::builder().cookie_store(true).build().expect("client");
    let resp = http
        .post(format!("{base}{}", routes::PAIR))
        .json(&json!({ "token": TOKEN }))
        .send()
        .await
        .expect("pair");
    assert_eq!(resp.status(), 200, "pairing succeeds");
    let boot: Value = http
        .post(format!("{base}{}", routes::BOOTSTRAP))
        .json(&json!({}))
        .send()
        .await
        .expect("bootstrap")
        .json()
        .await
        .expect("bootstrap json");
    let csrf = boot["csrf_token"].as_str().expect("csrf token").to_owned();
    Harness { base, http, csrf, _dir: dir, _serve: serve }
}

impl Harness {
    /// POST with the session cookie and the CSRF header; returns the status and the parsed body.
    async fn post(&self, path: &str, body: &Value) -> (u16, Value) {
        let resp = self
            .http
            .post(format!("{}{path}", self.base))
            .header(CSRF_HEADER, &self.csrf)
            .json(body)
            .send()
            .await
            .expect("request");
        let status = resp.status().as_u16();
        (status, resp.json::<Value>().await.unwrap_or(Value::Null))
    }
}

/// The built-in ids of the catalog listing.
async fn builtin_ids(h: &Harness) -> Vec<String> {
    let (status, body) = h.post(routes::CATALOG_LIST, &json!({})).await;
    assert_eq!(status, 200);
    body["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .map(|e| e["spec"]["id"].as_str().expect("id").to_owned())
        .collect()
}

// Test 1: the catalog lists the built-ins with status; no cookie is 401 and no CSRF header is 403.
#[tokio::test]
async fn catalog_list_returns_builtins_and_enforces_auth_and_csrf() {
    let h = start(None).await;
    let (status, body) = h.post(routes::CATALOG_LIST, &json!({})).await;
    assert_eq!(status, 200);
    let entries = body["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 22, "the 22 built-ins");
    assert!(
        entries.iter().all(|e| e["status"].is_object() || e["status"].is_string()),
        "every entry has a status"
    );

    let no_cookie = reqwest::Client::new()
        .post(format!("{}{}", h.base, routes::CATALOG_LIST))
        .header(CSRF_HEADER, &h.csrf)
        .json(&json!({}))
        .send()
        .await
        .expect("request");
    assert_eq!(no_cookie.status().as_u16(), 401, "no cookie is 401");

    let no_csrf = h
        .http
        .post(format!("{}{}", h.base, routes::CATALOG_LIST))
        .json(&json!({}))
        .send()
        .await
        .expect("request");
    assert_eq!(no_csrf.status().as_u16(), 403, "no CSRF header is 403");
}

// Test 4: `agents/validate` lints a command line and persists nothing.
#[tokio::test]
async fn validate_lints_command_line_and_persists_nothing() {
    let h = start(None).await;
    let before = builtin_ids(&h).await.len();
    let (status, body) = h
        .post(
            routes::AGENTS_VALIDATE,
            &json!({ "kind": "command", "id": "lint-probe", "name": "Lint probe",
                     "command_line": "docker exec c agent" }),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["ok"], false, "docker exec without -i is refused");
    let errors = body["errors"].as_array().expect("errors");
    assert!(
        errors.iter().any(|e| e.as_str().is_some_and(|m| m.contains("-i"))),
        "the error explains the missing -i: {body}"
    );
    assert_eq!(body["preview"], Value::Null, "a refused command has no preview");
    assert_eq!(builtin_ids(&h).await.len(), before, "nothing was persisted");
    let (_, list) = h.post(routes::CATALOG_LIST, &json!({})).await;
    let ids: Vec<&str> =
        list["entries"].as_array().unwrap().iter().filter_map(|e| e["spec"]["id"].as_str()).collect();
    assert!(!ids.contains(&"lint-probe"), "the probe agent is not in the catalog");
}

// Test 8: with `agents.allow_custom = false` a command add is 403.
#[tokio::test]
async fn allow_custom_false_forbids_command_agents() {
    let h = start(Some(false)).await;
    let (status, body) = h
        .post(
            routes::AGENTS_ADD,
            &json!({ "kind": "command", "id": "custom-one", "name": "Custom", "command_line": "agent --acp" }),
        )
        .await;
    assert_eq!(status, 403);
    assert_eq!(body["code"], "forbidden", "the error names the forbidden category");
}

// Test 8: an oversized command line is refused before any catalog rule runs.
#[tokio::test]
async fn oversized_command_line_is_rejected() {
    let h = start(None).await;
    let long = "x".repeat(5 * 1024);
    let (status, _) = h
        .post(
            routes::AGENTS_ADD,
            &json!({ "kind": "command", "id": "too-long", "name": "Long", "command_line": long }),
        )
        .await;
    assert_eq!(status, 400, "a command line over 4 KB is a bad request");
}

// Test 10: secret values are write-only; responses show secret names only.
#[tokio::test]
async fn update_never_returns_secret_values() {
    let h = start(None).await;
    let id = builtin_ids(&h).await.into_iter().next().expect("a built-in");
    let (status, body) = h
        .post(
            routes::AGENTS_UPDATE,
            &json!({ "agent_id": id, "secrets": { "EXAMPLE_TOKEN": "synthetic-value-123" } }),
        )
        .await;
    assert_eq!(status, 200);
    let text = body.to_string();
    assert!(!text.contains("synthetic-value-123"), "the secret value is never returned");
    assert!(text.contains("EXAMPLE_TOKEN"), "the secret name is returned");
}

// Jobs: cancelling an unknown job is 404.
#[tokio::test]
async fn cancel_unknown_job_is_not_found() {
    let h = start(None).await;
    let (status, _) = h.post(routes::JOBS_CANCEL, &json!({ "job_id": "no-such-job" })).await;
    assert_eq!(status, 404);
}

// Test 5: an install whose method has confirm text is refused without the echoed text, and the 400 quotes it.
// The request is refused before any job starts, so no download is attempted.
#[tokio::test]
async fn install_without_confirm_is_bad_request_quoting_the_text() {
    let h = start(None).await;
    let (status, body) =
        h.post(routes::AGENTS_INSTALL, &json!({ "agent_id": "trae", "method": "script" })).await;
    assert_eq!(status, 400, "a script install without confirm is a bad request");
    let text = body.to_string();
    assert!(text.contains("Runs the vendor's install script"), "the 400 quotes the confirm text: {text}");
}

// Test 11: the CSRF check guards `agents/install` too. A POST without the header is 403 and starts no job.
#[tokio::test]
async fn install_without_csrf_header_is_forbidden() {
    let h = start(None).await;
    let resp = h
        .http
        .post(format!("{}{}", h.base, routes::AGENTS_INSTALL))
        .json(&json!({ "agent_id": "trae", "method": "script", "confirm": "x" }))
        .send()
        .await
        .expect("request");
    assert_eq!(resp.status().as_u16(), 403, "no CSRF header on install is 403");
}

// Test 6: the registry is unreachable; refresh still answers 200 with offline = true.
#[tokio::test]
async fn refresh_with_registry_down_is_ok_and_offline() {
    let h = start(None).await;
    let (status, body) = h.post(routes::CATALOG_REFRESH, &json!({})).await;
    assert_eq!(status, 200, "an offline registry is not an error");
    assert_eq!(body["offline"], true, "the snapshot is flagged offline");
}
