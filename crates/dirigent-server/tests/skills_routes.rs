//! Route tests for skill packs (P4 PB19): install, list, remove, adopt and backup through the real HTTP stack.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use dirigent_protocol::{CSRF_HEADER, routes};
use serde_json::{Value, json};
use support::{Client, TestServer};

/// The research pack in the repository root.
fn research_pack() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packs/research")
}

/// Sends a `DELETE` with the CSRF header and returns the status.
async fn delete(client: &Client, path: &str) -> u16 {
    let resp = client
        .http
        .delete(format!("{}{path}", client.base))
        .header(CSRF_HEADER, &client.csrf)
        .send()
        .await
        .expect("delete request");
    resp.status().as_u16()
}

/// Sends a `GET` and returns the status and parsed JSON body.
async fn get_json(client: &Client, path: &str) -> (u16, Value) {
    let resp = client.http.get(format!("{}{path}", client.base)).send().await.expect("get request");
    let status = resp.status().as_u16();
    (status, resp.json::<Value>().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn install_list_and_remove_research_pack_over_http() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let pack_path = research_pack().canonicalize().expect("pack path");

    let (status, body) =
        client.post_json(routes::SKILLS_PACKS, &json!({ "path": pack_path.to_string_lossy() })).await;
    assert_eq!(status, 201, "install: {body}");
    assert_eq!(body["id"], "any:research");

    let (status, list) = get_json(&client, routes::SKILLS_PACKS).await;
    assert_eq!(status, 200);
    assert_eq!(list["packs"][0]["id"], "any:research");
    assert_eq!(list["packs"][0]["files"], 3);

    let skills = server.data_dir.join("agents/any/skills/skills");
    assert!(skills.join("web-research/SKILL.md").is_file(), "installed file present");

    let status = delete(&client, &routes::SKILLS_PACK.replace("{id}", "any:research")).await;
    assert_eq!(status, 204, "remove");
    assert!(!skills.join("web-research/SKILL.md").exists(), "pack file removed");
}

#[tokio::test]
async fn install_without_csrf_is_refused() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let pack_path = research_pack().canonicalize().expect("pack path");

    let resp = client
        .http
        .post(format!("{}{}", client.base, routes::SKILLS_PACKS))
        .json(&json!({ "path": pack_path.to_string_lossy() }))
        .send()
        .await
        .expect("request");
    assert_eq!(resp.status().as_u16(), 403, "a POST without the CSRF header must be refused");
    assert!(!server.data_dir.join("skills/index.json").exists(), "nothing written");
}

#[tokio::test]
async fn backup_writes_archive_under_backups_skills() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let pack_path = research_pack().canonicalize().expect("pack path");
    let (status, _) =
        client.post_json(routes::SKILLS_PACKS, &json!({ "path": pack_path.to_string_lossy() })).await;
    assert_eq!(status, 201);

    let path = routes::SKILLS_PACK_BACKUP.replace("{id}", "any:research");
    let (status, body) = client.post_json(&path, &json!({})).await;
    assert_eq!(status, 200, "backup: {body}");
    let file = body["file"].as_str().expect("file name");
    assert!(
        file.starts_with("research-1.0.0-")
            && std::path::Path::new(file).extension().is_some_and(|e| e.eq_ignore_ascii_case("tar")),
        "got {file}"
    );
    assert!(server.data_dir.join("backups/skills").join(file).is_file());
    let _ = fs::metadata(server.data_dir.join("backups/skills").join(file)).expect("archive exists");
}
