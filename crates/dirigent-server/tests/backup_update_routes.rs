//! PFP3 and PFP4 server routes: backup round trip, wrong passphrase, dry-run restore, the unpaired 401, and the update
//! check and apply guards, through the real HTTP stack.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use std::fs;

use dirigent_protocol::routes;
use dirigent_store::Store;
use serde_json::{Value, json};
use support::{Client, TestOptions, TestServer};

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

/// The real database file of a test server.
fn db_path(server: &TestServer) -> std::path::PathBuf {
    server.data_dir.join("dirigent.sqlite3")
}

/// Rewrites the `app` settings document directly in the store (simulates a later change).
fn set_theme(db: &std::path::Path, theme: &str) {
    let store = Store::open(db).unwrap();
    store.set_setting("app", &json!({ "general": { "theme": theme } })).unwrap();
}

#[tokio::test]
async fn backup_round_trip_restores_the_database() {
    let server = TestServer::start_with(TestOptions {
        settings: Some(json!({ "general": { "theme": "dark" } })),
        ..TestOptions::default()
    })
    .await;
    let client = Client::pair(&server).await;
    let file = create_backup(&client).await;

    // A later change must be undone by the restore (the backup is a
    // consistent snapshot of the real database, not of JSON files).
    set_theme(&db_path(&server), "light");
    let plan_body = json!({ "file": file, "passphrase": PASS });
    let (status, plan) = client.post_json(routes::BACKUP_RESTORE_PLAN, &plan_body).await;
    assert_eq!(status, 200, "planning the restore: {plan}");
    assert_eq!(plan["schema_version"], 14);

    let (status, applied) = client
        .post_json(routes::BACKUP_RESTORE, &json!({ "file": file, "passphrase": PASS, "confirm": true }))
        .await;
    assert_eq!(status, 200, "applying the restore: {applied}");
    assert_eq!(applied["applied"], true);
    assert_eq!(applied["restart_required"], true, "the swap takes effect at restart: {applied}");
    assert!(!applied["pre_snapshot"].is_null(), "a pre-restore snapshot is taken: {applied}");
    drop(client);

    // After a restart the restored database is the live one.
    let dir = server.shutdown();
    let db = dir.path().join("dirigent.sqlite3");
    let store = Store::open(&db).unwrap();
    assert_eq!(store.get_setting("app").unwrap().unwrap(), json!({ "general": { "theme": "dark" } }));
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
    let server = TestServer::start_with(TestOptions {
        settings: Some(json!({ "general": { "theme": "dark" } })),
        ..TestOptions::default()
    })
    .await;
    let client = Client::pair(&server).await;
    let file = create_backup(&client).await;
    set_theme(&db_path(&server), "light");

    let dry = json!({ "file": file, "passphrase": PASS });
    let (status, body) = client.post_json(routes::BACKUP_RESTORE, &dry).await;
    assert_eq!(status, 200, "a dry run answers the plan: {body}");
    assert_eq!(body["applied"], false);
    let store = Store::open(&db_path(&server)).unwrap();
    assert_eq!(
        store.get_setting("app").unwrap().unwrap(),
        json!({ "general": { "theme": "light" } }),
        "a dry run must not change the database"
    );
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
