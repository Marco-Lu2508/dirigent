//! ED19 acceptance tests: the path index of each project root is created with the project, built in the background,
//! dropped with it (watcher included), capped, and marks ignored entries in the files list.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use dirigent_files::WorkspaceRoot;
use dirigent_protocol::routes;
use dirigent_server::search::index_map::{IndexMap, MAX_LIVE_INDEXES};
use serde_json::{Value, json};
use support::{Client, TestOptions, TestServer};

/// Longest a registered project may take to show its index built.
const READY: Duration = Duration::from_secs(3);

/// Starts a server with `root` as the only project root, pairs a client and adds `root` as a project.
async fn start(root: &Path) -> (TestServer, Client, String) {
    let canonical = fs::canonicalize(root).unwrap().display().to_string();
    let options = TestOptions {
        settings: Some(json!({ "general": { "project_roots": [canonical] } })),
        ..TestOptions::default()
    };
    let server = TestServer::start_with(options).await;
    let client = Client::pair(&server).await;
    let (status, body) =
        client.post_json(routes::PROJECT_ADD, &json!({ "path": root.display().to_string() })).await;
    assert_eq!(status, 200, "adding the project: {body}");
    let id = body["id"].as_str().unwrap().to_owned();
    (server, client, id)
}

/// Polls the index status of `id` until `done` holds, or fails when `wait` passes first.
async fn poll_status(client: &Client, id: &str, wait: Duration, done: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + wait;
    loop {
        let (status, body) = client.post_json(routes::SEARCH_INDEX_STATUS, &json!({ "root": id })).await;
        assert_eq!(status, 200, "{body}");
        if done(&body) {
            return body;
        }
        assert!(Instant::now() < deadline, "index status not reached within {wait:?}: {body}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Waits until the index of `id` is built: not building, with a build time.
async fn wait_built(client: &Client, id: &str, wait: Duration) -> Value {
    poll_status(client, id, wait, |b| b["building"] == false && !b["built_at_ms"].is_null()).await
}

/// Test 1: a registered project shows its files in the index status within 3 s, and not building.
#[tokio::test]
async fn registered_project_is_indexed_within_three_seconds() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    fs::create_dir_all(root.join("src")).unwrap();
    for name in ["a.txt", "src/b.rs", "src/c.rs"] {
        fs::write(root.join(name), "x\n").unwrap();
    }
    let (_server, client, id) = start(&root).await;
    let body = wait_built(&client, &id, READY).await;
    assert_eq!(body["files"], 3, "{body}");
    assert_eq!(body["building"], false, "{body}");
}

/// Test 2: concurrent first calls create one index, through HTTP and directly on the map.
#[tokio::test]
async fn concurrent_first_calls_create_one_index() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.txt"), "x\n").unwrap();
    let (server, client, id) = start(&root).await;
    let body = json!({ "root": id });
    let (first, second) = tokio::join!(
        client.post_json(routes::SEARCH_INDEX_STATUS, &body),
        client.post_json(routes::SEARCH_INDEX_STATUS, &body),
    );
    assert_eq!((first.0, second.0), (200, 200));
    let stats = server.app.search.indexes.stats();
    assert_eq!((stats.created, stats.live), (1, 1), "{stats:?}");

    let tmp2 = tempfile::tempdir().unwrap();
    let root2 = WorkspaceRoot::register(tmp2.path()).unwrap();
    let map = IndexMap::default();
    let _a = map.get_or_create("p", &root2);
    let _b = map.get_or_create("p", &root2);
    let stats = map.stats();
    assert_eq!((stats.created, stats.live, stats.live_watchers), (1, 1, 1), "{stats:?}");
}

/// Test 3: removing a project drops its index and its watcher.
#[tokio::test]
async fn removing_a_project_drops_its_index_and_watcher() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.txt"), "x\n").unwrap();
    let (server, client, id) = start(&root).await;
    wait_built(&client, &id, READY).await;
    assert_eq!(server.app.search.indexes.stats().live_watchers, 1);

    let (status, body) = client.post_json(routes::PROJECT_REMOVE, &json!({ "project_id": id })).await;
    assert_eq!(status, 200, "{body}");
    let after = server.app.search.indexes.stats();
    assert_eq!((after.live, after.live_watchers), (0, 0), "{after:?}");
}

/// Test 4: the files list marks the entries of a gitignored directory as ignored.
#[tokio::test]
async fn files_list_marks_gitignored_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    fs::create_dir_all(root.join("build")).unwrap();
    fs::write(root.join(".gitignore"), "build/\n").unwrap();
    fs::write(root.join("build/out.txt"), "x\n").unwrap();
    fs::write(root.join("keep.txt"), "x\n").unwrap();
    let (_server, client, id) = start(&root).await;
    wait_built(&client, &id, READY).await;

    let (status, body) = client.post_json(routes::FILES_LIST, &json!({ "root": id, "path": "build" })).await;
    assert_eq!(status, 200, "{body}");
    let entries = body["entries"].as_array().unwrap();
    assert!(!entries.is_empty(), "{body}");
    for entry in entries {
        assert_eq!(entry["ignored"], true, "{entry}");
    }
}

/// Test 5: one index per root, however many requests come in. A map asked for the same root many times creates one.
#[tokio::test]
async fn one_index_per_root_not_per_request() {
    let tmp = tempfile::tempdir().unwrap();
    let root = WorkspaceRoot::register(tmp.path()).unwrap();
    let map = IndexMap::default();
    for _ in 0..10 {
        let _handle = map.get_or_create("same", &root);
    }
    let stats = map.stats();
    assert_eq!(stats.created, 1, "{stats:?}");
    assert_eq!(stats.live, 1, "{stats:?}");
}

/// Robustness: a root deleted from disk while indexed. A rebuild finishes with no files; nothing panics.
#[tokio::test]
async fn deleted_root_rebuilds_empty_without_panic() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("gone");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.txt"), "x\n").unwrap();
    let canonical = WorkspaceRoot::register(&root).unwrap();
    let map = IndexMap::default();
    let handle = map.get_or_create("gone", &canonical);
    assert!(handle.rebuild());
    let deadline = Instant::now() + READY;
    while handle.status().building || handle.status().built_at_ms == 0 {
        assert!(Instant::now() < deadline, "first build did not finish");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(handle.status().files, 1);

    fs::remove_dir_all(&root).unwrap();
    assert!(handle.rebuild());
    let deadline = Instant::now() + READY;
    while handle.status().building {
        assert!(Instant::now() < deadline, "rebuild of a deleted root did not finish");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(handle.status().files, 0);
    assert!(handle.status().built_at_ms != 0);
}

/// Robustness: a folder that cannot be read. The build ends with an empty index and a built time, not a panic or a
/// stuck `building` flag.
#[cfg(unix)]
#[tokio::test]
async fn unreadable_folder_reports_built_empty_index() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("locked");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.txt"), "x\n").unwrap();
    let canonical = WorkspaceRoot::register(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o000)).unwrap();
    let map = IndexMap::default();
    let handle = map.get_or_create("locked", &canonical);
    assert!(handle.rebuild());
    let deadline = Instant::now() + READY;
    while handle.status().building || handle.status().built_at_ms == 0 {
        assert!(Instant::now() < deadline, "build of an unreadable folder did not finish");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(handle.status().files, 0);
}

/// Cap: more projects than `MAX_LIVE_INDEXES` keep at most that many live indexes and watchers; the oldest go first.
#[tokio::test]
async fn live_indexes_and_watchers_are_capped() {
    let tmp = tempfile::tempdir().unwrap();
    let map = IndexMap::default();
    let total = MAX_LIVE_INDEXES + 4;
    for i in 0..total {
        let dir = tmp.path().join(format!("p{i}"));
        fs::create_dir_all(&dir).unwrap();
        let root = WorkspaceRoot::register(&dir).unwrap();
        let _handle = map.get_or_create(&format!("p{i}"), &root);
    }
    let stats = map.stats();
    assert_eq!(stats.created, total, "{stats:?}");
    assert_eq!(stats.live, MAX_LIVE_INDEXES, "{stats:?}");
    assert_eq!(stats.live_watchers, MAX_LIVE_INDEXES, "{stats:?}");
}

/// Test 6: a search started right after the project is added returns results within the bound, because the
/// registration already started the build and `ready_index` waits for that running build only.
#[tokio::test]
async fn first_search_after_add_returns_within_bound() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("main_entry.rs"), "x\n").unwrap();
    let (_server, client, id) = start(&root).await;
    let started = Instant::now();
    let (status, body) =
        client.post_json(routes::SEARCH_FILES, &json!({ "root": id, "query": "main", "limit": 10 })).await;
    assert_eq!(status, 200, "{body}");
    assert!(started.elapsed() < READY, "first search took {:?}", started.elapsed());
    let matches = body["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 1, "{body}");
    assert_eq!(matches[0]["path"], "main_entry.rs", "{body}");
}
