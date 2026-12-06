//! TERM10 acceptance tests: the log query, clear and download routes, and the file sink.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs, clippy::print_stdout)]

mod support;

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;

use dirigent_protocol::{CSRF_HEADER, SESSION_COOKIE, routes};
use dirigent_server::auth::sha256_hex;
use dirigent_server::logs::FileSink;
use dirigent_types::{LogEntry, LogLevel};
use serde_json::Value;
use support::{Client, TestServer};

/// Pushes one entry into the server's ring, as the tracing layer would.
fn push(server: &TestServer, level: LogLevel, message: &str) {
    server.app.logs.ring.push_with(|seq| LogEntry {
        seq,
        time_ms: 0,
        level,
        target: "test".to_owned(),
        message: message.to_owned(),
        fields: BTreeMap::new(),
    });
}

/// GET of a path with the client's session cookie; returns the status and the parsed JSON body.
async fn get_json(client: &Client, path: &str) -> (u16, Value) {
    let resp = client.http.get(format!("{}{path}", client.base)).send().await.expect("request");
    let status = resp.status().as_u16();
    let body = resp.json::<Value>().await.unwrap_or(Value::Null);
    (status, body)
}

#[tokio::test]
async fn test1_level_filter_keeps_only_errors_and_more_severe() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    for _ in 0..4 {
        push(&server, LogLevel::Info, "routine");
    }
    push(&server, LogLevel::Error, "broken");
    let (status, body) = get_json(&client, "/api/v1/logs?level=error").await;
    assert_eq!(status, 200);
    let entries = body["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 1, "one error entry");
    assert_eq!(entries[0]["message"], "broken");
    assert!(body.get("next").is_none_or(Value::is_null), "no next page: {body}");
}

#[tokio::test]
async fn test2_query_is_case_insensitive_substring_on_message() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    push(&server, LogLevel::Info, "alpha");
    push(&server, LogLevel::Info, "beta");
    let (status, body) = get_json(&client, "/api/v1/logs?q=ALP").await;
    assert_eq!(status, 200);
    let messages: Vec<&str> =
        body["entries"].as_array().unwrap().iter().map(|e| e["message"].as_str().unwrap()).collect();
    assert_eq!(messages, vec!["alpha"]);
}

#[tokio::test]
async fn test3_limit_is_bounded_to_1_through_500() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    for i in 0..600 {
        push(&server, LogLevel::Info, &format!("entry {i}"));
    }
    let (status, _) = get_json(&client, "/api/v1/logs?limit=501").await;
    assert_eq!(status, 400, "limit above 500 is rejected");
    let (status, body) = get_json(&client, "/api/v1/logs?limit=500").await;
    assert_eq!(status, 200);
    assert_eq!(body["entries"].as_array().unwrap().len(), 500);
    assert!(body["next"].is_u64(), "next is set when more entries follow");
}

#[tokio::test]
async fn test4_every_log_route_requires_a_session_cookie() {
    let server = TestServer::start().await;
    let _client = Client::pair(&server).await;
    push(&server, LogLevel::Info, "secret-looking content");
    let plain = reqwest::Client::new();
    let base = format!("http://{}", server.addr);
    let get_query = plain.get(format!("{base}{}", routes::LOG_QUERY)).send().await.unwrap();
    let delete = plain.delete(format!("{base}{}", routes::LOG_CLEAR)).send().await.unwrap();
    let download = plain.get(format!("{base}{}", routes::LOG_DOWNLOAD)).send().await.unwrap();
    for resp in [get_query, delete, download] {
        assert_eq!(resp.status().as_u16(), 401);
        let text = resp.text().await.unwrap();
        assert!(!text.contains("secret-looking content"), "no log content without a cookie");
    }
}

#[tokio::test]
async fn test5_clear_with_csrf_leaves_only_the_audit_line() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    for i in 0..3 {
        push(&server, LogLevel::Info, &format!("old {i}"));
    }
    let resp = client
        .http
        .delete(format!("{}{}", client.base, routes::LOG_CLEAR))
        .header(CSRF_HEADER, &client.csrf)
        .send()
        .await
        .expect("request");
    assert_eq!(resp.status().as_u16(), 204);
    let (status, body) = get_json(&client, "/api/v1/logs").await;
    assert_eq!(status, 200);
    let entries = body["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "only the audit line remains");
    let message = entries[0]["message"].as_str().unwrap();
    let cookie_value = client.cookie.split('=').nth(1).unwrap_or_default().trim_end_matches(';').to_owned();
    let session_hash = sha256_hex(&cookie_value);
    assert!(message.contains(&session_hash[..12]), "audit line names the session: {message}");
    assert!(!message.contains(&cookie_value), "audit line never names the cookie value");
    assert!(!message.contains(SESSION_COOKIE), "audit line carries no cookie name");
}

#[tokio::test]
async fn test6_file_sink_rotates_into_three_kept_files_mode_0600() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("dirigent.log");
    let sink = FileSink::with_limit(path.clone(), 10 * 1024 * 1024);
    let filler = "x".repeat(1000);
    // Enough 1 KB entries for the active file to rotate four times (5 files' worth of data).
    for seq in 1..=45_000_u64 {
        sink.write(&LogEntry {
            seq,
            time_ms: 0,
            level: LogLevel::Info,
            target: "test".to_owned(),
            message: filler.clone(),
            fields: BTreeMap::new(),
        });
    }
    let mut names: Vec<String> = std::fs::read_dir(dir.path())
        .expect("read dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, vec!["dirigent.log", "dirigent.log.1", "dirigent.log.2", "dirigent.log.3"]);
    for name in &names {
        let mode = std::fs::metadata(dir.path().join(name)).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{name} is mode 0600");
    }
}
