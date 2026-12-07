//! PFP3 and PFP4 server routes: backup round trip, wrong passphrase, dry-run restore, the unpaired 401, and the update
//! check and apply guards, through the real HTTP stack.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use std::fs;

use dirigent_protocol::routes;
use serde_json::{Value, json};
use support::{Client, TestServer};

/// Passphrase of the synthetic test backups. Not a secret.
const PASS: &str = "synthetic passphrase for tests";
/// Content of the synthetic settings document written into the data directory.
const SETTINGS: &str = "{\"general\":{\"theme\":\"dark\"}}";

/// Writes a synthetic settings file into the server's data directory and returns the file path.
fn seed_settings(server: &TestServer) -> std::path::PathBuf {
    let path = server.data_dir.join("settings.json");
    fs::write(&path, SETTINGS).unwrap();
    path
}

/// Creates a backup of the settings scope; returns the file name (the last path component of the report).
async fn create_backup(client: &Client) -> String {
    let (status, body) =
        client.post_json(routes::BACKUP_CREATE, &json!({ "scopes": ["settings"], "passphrase": PASS })).await;
    assert_eq!(status, 200, "creating the backup: {body}");
    let path = body["path"].as_str().unwrap();
    std::path::Path::new(path).file_name().unwrap().to_string_lossy().into_owned()
}

#[tokio::test]
async fn backup_round_trip_restores_the_settings_file() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let settings = seed_settings(&server);
    let file = create_backup(&client).await;

    fs::remove_file(&settings).unwrap();
    let plan_body = json!({ "file": file, "passphrase": PASS });
    let (status, plan) = client.post_json(routes::BACKUP_RESTORE_PLAN, &plan_body).await;
    assert_eq!(status, 200, "planning the restore: {plan}");
    assert_eq!(plan["files"][0]["exists"], false);

    let (status, applied) = client
        .post_json(routes::BACKUP_RESTORE, &json!({ "file": file, "passphrase": PASS, "confirm": true }))
        .await;
    assert_eq!(status, 200, "applying the restore: {applied}");
    assert_eq!(applied["applied"], true);
    assert_eq!(fs::read_to_string(&settings).unwrap(), SETTINGS);
}

#[tokio::test]
async fn wrong_passphrase_is_refused() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    seed_settings(&server);
    let file = create_backup(&client).await;

    let wrong = json!({ "file": file, "passphrase": "not the passphrase" });
    let (status, body) = client.post_json(routes::BACKUP_RESTORE_PLAN, &wrong).await;
    assert_eq!(status, 400, "a wrong passphrase must be refused: {body}");
    assert!(!body.to_string().contains("not the passphrase"), "the passphrase is never echoed");
}

#[tokio::test]
async fn restore_dry_run_changes_nothing() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let settings = seed_settings(&server);
    let file = create_backup(&client).await;
    fs::remove_file(&settings).unwrap();

    let dry = json!({ "file": file, "passphrase": PASS });
    let (status, body) = client.post_json(routes::BACKUP_RESTORE, &dry).await;
    assert_eq!(status, 200, "a dry run answers the plan: {body}");
    assert_eq!(body["applied"], false);
    assert!(!settings.exists(), "a dry run must not write any file");
}

#[tokio::test]
async fn backup_routes_refuse_an_unpaired_client() {
    let server = TestServer::start().await;
    let http = reqwest::Client::new();
    let resp = http
        .post(server.url(routes::BACKUP_CREATE))
        .json(&json!({ "scopes": ["settings"], "passphrase": PASS }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 401);
}

#[tokio::test]
async fn update_status_reports_unsigned_before_any_check() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let resp = client.http.get(format!("{}{}", client.base, routes::UPDATE_STATUS)).send().await.unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["signed"], false, "no manifest has been verified yet");
    assert!(body["latest"].is_null());
}

#[tokio::test]
async fn update_check_without_a_configured_url_is_unsupported() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, _) = client.post_status(routes::UPDATE_CHECK, &json!({})).await;
    assert_eq!(status.as_u16(), 422, "no manifest URL means the update control is hidden, not faked");
}

#[tokio::test]
async fn update_apply_without_confirm_is_refused() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, body) = client.post_status(routes::UPDATE_APPLY, &json!({ "confirm": false })).await;
    assert_eq!(status.as_u16(), 400, "apply without confirm must be refused: {body:?}");
}
