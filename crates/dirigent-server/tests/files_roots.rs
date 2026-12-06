//! ED13 acceptance tests: the project root registry and the request guard of the files API.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use std::io::Write;
use std::sync::{Arc, Mutex};

use dirigent_files::{FilesError, WorkspaceRoot};
use dirigent_protocol::api::ErrorCode;
use dirigent_protocol::routes;
use dirigent_server::files::refuse;
use dirigent_server::files::roots::resolve_root;
use dirigent_types::{FileVersion, PathError, WorkspacePath};
use serde_json::json;
use support::{Client, TestServer};

/// Test 1: a registered root resolves; an unknown id gives 404 with the exact body and no path in it.
#[tokio::test]
async fn registered_root_resolves_and_unknown_id_gives_exact_404_body() {
    let server = TestServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let canonical = std::fs::canonicalize(dir.path()).unwrap();
    server.app.files.register("proj-a", dir.path()).unwrap();

    let root = resolve_root(&server.app, "proj-a").unwrap();
    assert_eq!(root.path(), canonical.as_path());

    let err = resolve_root(&server.app, "nope").unwrap_err();
    assert_eq!(err.status().as_u16(), 404);
    assert_eq!(
        serde_json::to_value(&err.0).unwrap(),
        json!({ "code": "not_found", "message": "unknown project root" }),
    );
}

/// Test 2: malformed identifiers give 400 before any lookup; a well-formed 64-byte unknown id gives 404.
#[tokio::test]
async fn identifier_is_validated_before_lookup() {
    let server = TestServer::start().await;
    let long = "a".repeat(65);
    for bad in ["../x", "", "a b", long.as_str()] {
        let err = resolve_root(&server.app, bad).unwrap_err();
        assert_eq!((err.status().as_u16(), err.0.code), (400, ErrorCode::BadRequest), "{bad:?}");
    }
    let err = resolve_root(&server.app, &"a".repeat(64)).unwrap_err();
    assert_eq!((err.status().as_u16(), err.0.code), (404, ErrorCode::NotFound));
}

/// Names every `FilesError` variant. A new variant stops this match from compiling, which forces a row in the table.
fn variant_name(err: &FilesError) -> &'static str {
    match err {
        FilesError::PathEscapesRoot => "PathEscapesRoot",
        FilesError::NotFound => "NotFound",
        FilesError::NotADirectory => "NotADirectory",
        FilesError::NotAFile => "NotAFile",
        FilesError::Io(_) => "Io",
        FilesError::InvalidPath(_) => "InvalidPath",
        FilesError::Conflict { .. } => "Conflict",
        FilesError::TooLarge { .. } => "TooLarge",
        FilesError::NotText => "NotText",
    }
}

/// Test 3: each `FilesError` variant maps to its status and code.
#[test]
fn each_files_error_maps_to_its_status_and_code() {
    let version = FileVersion { size: 1, modified_ms: 0, sha256_hex: "00".repeat(32) };
    let rows: [(FilesError, u16, ErrorCode); 9] = [
        (FilesError::PathEscapesRoot, 400, ErrorCode::BadRequest),
        (FilesError::NotFound, 404, ErrorCode::NotFound),
        (FilesError::NotADirectory, 400, ErrorCode::BadRequest),
        (FilesError::NotAFile, 400, ErrorCode::BadRequest),
        (FilesError::Io(std::io::ErrorKind::PermissionDenied), 500, ErrorCode::Internal),
        (FilesError::InvalidPath(PathError::Empty), 400, ErrorCode::BadRequest),
        (FilesError::Conflict { current: version }, 409, ErrorCode::Conflict),
        (FilesError::TooLarge { size: 11 * 1024 * 1024 }, 400, ErrorCode::BadRequest),
        (FilesError::NotText, 400, ErrorCode::BadRequest),
    ];
    for (err, status, code) in rows {
        let name = variant_name(&err);
        let mapped = dirigent_server::files::http_error(&err);
        assert_eq!((mapped.status().as_u16(), mapped.0.code), (status, code), "{name}");
        let body = serde_json::to_value(&mapped.0).unwrap();
        assert_eq!(body["code"], serde_json::to_value(code).unwrap(), "{name} body code");
        assert!(body["message"].is_string(), "{name} body message");
    }
}

/// In-memory sink for the captured `tracing` output.
struct Sink(Arc<Mutex<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Test 5: a request that fails with `Io` logs the relative path and never the absolute root.
#[test]
fn io_failure_logs_relative_path_only() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("file.txt"), b"x").unwrap();
    let canonical = std::fs::canonicalize(dir.path()).unwrap();
    let root = WorkspaceRoot::register(dir.path()).unwrap();
    let path = WorkspacePath::new("file.txt/inner").unwrap();
    let err = root.resolve(&path).unwrap_err();
    assert!(matches!(err, FilesError::Io(_)), "{err:?}");

    let sink = Arc::new(Mutex::new(Vec::new()));
    let writer = Arc::clone(&sink);
    let subscriber =
        tracing_subscriber::fmt().with_ansi(false).with_writer(move || Sink(Arc::clone(&writer))).finish();
    let http = tracing::subscriber::with_default(subscriber, || {
        refuse("files.open", "proj-a", "file.txt/inner", &err)
    });

    assert_eq!(http.status().as_u16(), 500);
    let logged = String::from_utf8(sink.lock().unwrap().clone()).unwrap();
    assert!(logged.contains("file.txt/inner"), "relative path missing from log: {logged}");
    assert!(logged.contains("proj-a"), "root identifier missing from log: {logged}");
    assert!(!logged.contains(canonical.to_str().unwrap()), "absolute root in log: {logged}");
}

/// Test 6: a project's root is registered on add and gone after remove.
#[tokio::test]
async fn removing_a_project_drops_its_root() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("gamma");
    std::fs::create_dir_all(&folder).unwrap();

    let (status, body) =
        client.post_json(routes::PROJECT_ADD, &json!({ "path": folder.to_str().unwrap() })).await;
    assert_eq!(status, 200, "add: {body}");
    let id = body["id"].as_str().unwrap().to_owned();
    assert!(resolve_root(&server.app, &id).is_ok(), "root registered on add");

    let (status, body) = client.post_json(routes::PROJECT_REMOVE, &json!({ "project_id": id })).await;
    assert_eq!(status, 200, "remove: {body}");
    let err = resolve_root(&server.app, &id).unwrap_err();
    assert_eq!(err.0.code, ErrorCode::NotFound, "root dropped on remove");
}
