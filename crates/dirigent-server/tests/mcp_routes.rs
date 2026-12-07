//! Route tests for MCP servers (P4 PB17): add, preview, confirm, spawn with secrets, remove, scan and the audit log,
//! through the real HTTP stack. Invalid input answers 422 `invalid_input` (the spec decides, see the route module).
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, OnceLock};

use dirigent_history::SourceEnv;
use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_store::SecretStore;
use serde_json::{Value, json};
use support::{Client, TestOptions, TestServer};
use tracing_subscriber::fmt::MakeWriter;

/// Every log line of the process as JSON lines; installed once (the server logs from its own threads).
static LOG: OnceLock<Mutex<Vec<u8>>> = OnceLock::new();
static INSTALL: Once = Once::new();

struct Buffer;

impl std::io::Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        LOG.get_or_init(|| Mutex::new(Vec::new())).lock().expect("log").extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct Maker;

impl<'a> MakeWriter<'a> for Maker {
    type Writer = Buffer;

    fn make_writer(&'a self) -> Buffer {
        Buffer
    }
}

fn capture_log() {
    INSTALL.call_once(|| {
        let subscriber =
            tracing_subscriber::fmt().json().with_writer(Maker).with_max_level(tracing::Level::INFO).finish();
        let _ = tracing::subscriber::set_global_default(subscriber);
    });
}

fn log_bytes() -> Vec<u8> {
    LOG.get_or_init(|| Mutex::new(Vec::new())).lock().expect("log").clone()
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle.as_bytes())
}

/// A server whose home directory is a fresh temporary directory (kept alive by the returned guard).
async fn start() -> (TestServer, Client, tempfile::TempDir) {
    let home = tempfile::tempdir().expect("home");
    let path = home.path().to_path_buf();
    let configure: support::ConfigureFn = Box::new(move |config| {
        config.history_env = Some(SourceEnv::new(Some(path)));
    });
    let server =
        TestServer::start_with(TestOptions { configure: Some(configure), ..TestOptions::default() }).await;
    let client = Client::pair(&server).await;
    (server, client, home)
}

fn write_config(home: &Path, rel: &str, text: &str) -> PathBuf {
    let path = home.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    path
}

const CONFIG: &str = "{\n  \"mcpServers\": {\n    \"docs\": {\"command\": \"/opt/tools/docs\", \"args\": [], \"env\": {\"T\": \"secret://docs_token\", \"P\": \"plain-value-x\"}},\n    \"other\": {\"url\": \"https://mcp.example.test/x\"}\n  },\n  \"keep\":   [1,  2]\n}\n";

fn script(dir: &Path, out: &Path) -> PathBuf {
    let path = dir.join("mcp-probe");
    fs::write(&path, format!("#!/bin/sh\nprintenv GITHUB_TOKEN > '{}'\n", out.display())).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

async fn delete(client: &Client, id: &str) -> u16 {
    let url = format!("{}{}", client.base, routes::MCP_SERVER.replace("{id}", id));
    client.http.delete(url).header(CSRF_HEADER, &client.csrf).send().await.unwrap().status().as_u16()
}

async fn confirm(client: &Client, id: &str) -> (u16, Value) {
    client.post_json(&routes::MCP_CONFIRM.replace("{id}", id), &json!({})).await
}

async fn list(client: &Client) -> Value {
    let (status, bytes) = client.get_bytes(routes::MCP_SERVERS).await;
    assert_eq!(status, 200);
    serde_json::from_slice(&bytes).unwrap()
}

/// Test 1 through HTTP: the scan lists both servers; a plain value shows as `<redacted>`.
#[tokio::test]
async fn t1_scan_lists_servers_with_redacted_values() {
    let (_server, client, home) = start().await;
    write_config(home.path(), ".hermes/mcp.json", CONFIG);
    let body = list(&client).await;
    assert_eq!(body["scanned"].as_array().unwrap().len(), 2);
    let text = body.to_string();
    assert!(text.contains("secret://docs_token") && text.contains("<redacted>"));
    assert!(!text.contains("plain-value-x"));
}

/// Test 2: a config symlinked to a file outside the home is skipped; the target's text never appears.
#[tokio::test]
async fn t2_symlinked_config_is_skipped() {
    let (_server, client, home) = start().await;
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("hosts");
    fs::write(&target, "10.0.0.1 marker-host-line").unwrap();
    fs::create_dir_all(home.path().join(".hermes")).unwrap();
    std::os::unix::fs::symlink(&target, home.path().join(".hermes/mcp.json")).unwrap();
    let body = list(&client).await;
    assert_eq!(body["scanned"].as_array().unwrap().len(), 0);
    assert_eq!(body["skipped"].as_array().unwrap().len(), 1);
    assert!(!body.to_string().contains("marker-host-line"));
}

/// Test 3: a relative command answers 422 `command must be absolute`.
#[tokio::test]
async fn t3_relative_command_is_422() {
    let (_server, client, _home) = start().await;
    let (status, body) = client
        .post_json(routes::MCP_SERVERS, &json!({"name": "x", "transport": "stdio", "command": "sh"}))
        .await;
    assert_eq!(status, 422);
    assert_eq!(body["code"], "invalid_input");
    assert_eq!(body["message"], "command must be absolute");
}

/// Test 4: plain http to a public host is 422; loopback is 201 pending with the preview.
#[tokio::test]
async fn t4_http_needs_https_or_loopback() {
    let (_server, client, _home) = start().await;
    let (status, _) = client
        .post_json(
            routes::MCP_SERVERS,
            &json!({"name": "x", "transport": "http", "url": "http://example.com/mcp"}),
        )
        .await;
    assert_eq!(status, 422);
    let (status, body) = client
        .post_json(
            routes::MCP_SERVERS,
            &json!({"name": "x", "transport": "http", "url": "http://127.0.0.1:8080/mcp"}),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(body["status"], "pending");
    assert_eq!(body["preview"]["transport"], "http");
    assert_eq!(body["preview"]["url"], "http://127.0.0.1:8080/mcp");
}

/// Test 5: a plain value is 422 and the response does not echo it.
#[tokio::test]
async fn t5_plain_env_value_is_422_without_echo() {
    let (_server, client, home) = start().await;
    let body =
        json!({"name": "x", "transport": "stdio", "command": "/opt/tools/s", "env": {"TOKEN": "plain"}});
    let resp = client
        .http
        .post(format!("{}{}", client.base, routes::MCP_SERVERS))
        .header(CSRF_HEADER, &client.csrf)
        .header("content-type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 422);
    let text = resp.text().await.unwrap();
    assert!(!text.contains("plain"), "echoed: {text}");
    assert!(text.contains("TOKEN"));
    assert_eq!(list(&client).await["servers"].as_array().unwrap().len(), 0, "nothing stored");
    assert!(!home.path().join(".hermes").exists(), "nothing written");
}

/// Hostile and malformed requests: refused with 422, CSRF is required, a duplicate is 409.
#[tokio::test]
async fn hostile_requests_are_refused() {
    let (_server, client, home) = start().await;
    for name in ["a/b", "../../etc/passwd", "nul\u{0}x", "UPPER", &"a".repeat(200)] {
        let (status, _) = client
            .post_json(
                routes::MCP_SERVERS,
                &json!({"name": name, "transport": "stdio", "command": "/opt/tools/s"}),
            )
            .await;
        assert_eq!(status, 422, "{name:?}");
    }
    let (status, _) = client
        .post_json(
            routes::MCP_SERVERS,
            &json!({"name": "x", "transport": "stdio", "command": "/opt/tools/s", "args": vec!["a".repeat(5000)]}),
        )
        .await;
    assert_eq!(status, 422, "huge argument");
    let (status, body) = client
        .post_json(
            routes::MCP_SERVERS,
            &json!({"name": "x", "transport": "stdio", "command": "/opt/tools/s", "env_refs": {"T": "secret://A/b"}}),
        )
        .await;
    assert_eq!(status, 422);
    assert!(!body.to_string().contains("A/b"));
    let resp = client
        .http
        .post(format!("{}{}", client.base, routes::MCP_SERVERS))
        .json(&json!({"name": "x", "transport": "stdio", "command": "/opt/tools/s"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 403, "CSRF required");
    let good = json!({"name": "dup", "transport": "stdio", "command": "/opt/tools/s"});
    assert_eq!(client.post_json(routes::MCP_SERVERS, &good).await.0, 201);
    assert_eq!(client.post_json(routes::MCP_SERVERS, &good).await.0, 409, "duplicate name");
    write_config(home.path(), ".hermes/mcp.json", CONFIG);
    let existing = json!({"name": "docs", "transport": "stdio", "command": "/opt/tools/s"});
    assert_eq!(
        client.post_json(routes::MCP_SERVERS, &existing).await.0,
        409,
        "name already in the agent config"
    );
    assert_eq!(confirm(&client, "mcp-unknown").await.0, 404);
    assert_eq!(delete(&client, "mcp-unknown").await, 404);
}

/// Test 6: confirm, then remove: the config equals the pre-add bytes. Pending writes nothing; confirm needs CSRF.
#[tokio::test]
async fn t6_confirm_then_remove_restores_the_config_bytes() {
    let (server, client, home) = start().await;
    let path = write_config(home.path(), ".hermes/mcp.json", CONFIG);
    let before = fs::read(&path).unwrap();
    let work = tempfile::tempdir().unwrap();
    let probe = script(work.path(), &work.path().join("env.txt"));
    SecretStore::open(&server.data_dir, None).unwrap().put("mcp", "github_token", b"value-for-t6").unwrap();
    let body = json!({"name": "fresh", "transport": "stdio", "command": probe, "env_refs": {"GITHUB_TOKEN": "secret://github_token"}});
    let (status, added) = client.post_json(routes::MCP_SERVERS, &body).await;
    assert_eq!(status, 201, "{added}");
    assert_eq!(added["preview"]["argv"], json!([probe.display().to_string()]));
    assert_eq!(added["preview"]["env_keys"], json!(["GITHUB_TOKEN"]));
    assert_eq!(fs::read(&path).unwrap(), before, "a pending entry writes nothing");
    let id = added["id"].as_str().unwrap().to_owned();
    let unsigned = client.http.post(format!("{}{}", client.base, routes::MCP_CONFIRM.replace("{id}", &id)));
    assert_eq!(unsigned.json(&json!({})).send().await.unwrap().status(), 403, "confirm needs CSRF");
    assert_eq!(confirm(&client, &id).await.0, 200);
    assert_ne!(fs::read(&path).unwrap(), before);
    assert_eq!(confirm(&client, &id).await.0, 409, "second confirm");
    assert_eq!(delete(&client, &id).await, 204);
    assert_eq!(fs::read(&path).unwrap(), before, "bytes equal the pre-add bytes");
    assert_eq!(list(&client).await["servers"].as_array().unwrap().len(), 0);
}

/// Test 7: the child env holds the secret; the config bytes and the audit log do not (with a positive control).
#[tokio::test]
async fn t7_secret_reaches_the_child_but_not_the_config_or_the_log() {
    capture_log();
    let (server, client, home) = start().await;
    let value = format!("val-{}", uuid::Uuid::new_v4().simple());
    SecretStore::open(&server.data_dir, None).unwrap().put("mcp", "github_token", value.as_bytes()).unwrap();
    let work = tempfile::tempdir().unwrap();
    let out = work.path().join("env.txt");
    let probe = script(work.path(), &out);
    let body = json!({"name": "probe", "transport": "stdio", "command": probe, "env_refs": {"GITHUB_TOKEN": "secret://github_token"}});
    let (_, added) = client.post_json(routes::MCP_SERVERS, &body).await;
    let id = added["id"].as_str().unwrap().to_owned();
    assert_eq!(confirm(&client, &id).await.0, 200);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while fs::read_to_string(&out).map_or(true, |t| t.is_empty()) && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(fs::read_to_string(&out).unwrap().trim(), value, "the child env holds the value");
    let config = fs::read(home.path().join(".hermes/mcp.json")).unwrap();
    let index = fs::read(server.data_dir.join("mcp/index.json")).unwrap();
    let log = log_bytes();
    assert!(contains(&log, "mcp.confirm"), "the audit row exists");
    for (what, bytes) in [("config", &config), ("index", &index), ("audit log", &log)] {
        assert!(!contains(bytes, &value), "the {what} holds the secret");
    }
    let mut control = config.clone();
    control.extend_from_slice(value.as_bytes());
    assert!(contains(&control, &value), "positive control: the search finds a value that is present");
    assert!(contains(&config, "secret://github_token"));
    // An unset reference fails at confirm with the key named, not a value; nothing is written.
    let body = json!({"name": "unset", "transport": "stdio", "command": probe, "env_refs": {"MISSING": "secret://not_set"}});
    let (_, added) = client.post_json(routes::MCP_SERVERS, &body).await;
    let before = fs::read(home.path().join(".hermes/mcp.json")).unwrap();
    let (status, error) = confirm(&client, added["id"].as_str().unwrap()).await;
    assert_eq!(status, 422);
    assert!(error["message"].as_str().unwrap().contains("MISSING"));
    assert_eq!(fs::read(home.path().join(".hermes/mcp.json")).unwrap(), before);
    assert_eq!(delete(&client, &id).await, 204);
}
