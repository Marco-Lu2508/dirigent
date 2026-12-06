//! ED17 acceptance tests: the Office converter runner behind `FILES_OFFICE` (decision D11).
//!
//! The converter is the synthetic `fake_converter.sh` fixture. Its behaviour is chosen by the first two lines of the
//! document copy it is given (`mode=<name>`, `pid=<file>`), so no real Office binary runs and no network is used.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use dirigent_protocol::routes;
use dirigent_server::files::converter::{STDERR_CAP, stderr_excerpt};
use serde_json::{Value, json};
use support::{Client, TestOptions, TestServer};

const NO_CONVERTER: &str = "No Office converter is configured; download the file to open it.";
const FAILED: &str = "The converter failed; download the file instead.";

/// Copies the fixture into `dir` as an executable and returns its absolute path.
fn install_converter(dir: &Path) -> PathBuf {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/converter/fake_converter.sh");
    let dst = dir.join("fake_converter.sh");
    std::fs::copy(&src, &dst).unwrap();
    std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o755)).unwrap();
    dst
}

/// Settings document that points the Office converter at `converter`.
fn converter_settings(converter: &Path) -> Value {
    json!({ "files": { "office_converter": converter.to_str().unwrap() } })
}

/// Registers a fresh project folder as `proj-a` and writes a synthetic `.docx` with the given behaviour lines.
fn project_with_doc(server: &TestServer, mode: &str, pid: &Path, extra: &str) -> tempfile::TempDir {
    let project = tempfile::tempdir().unwrap();
    server.app.files.register("proj-a", project.path()).unwrap();
    let body = format!("mode={mode}\npid={}\n{extra}", pid.display());
    std::fs::write(project.path().join("report.docx"), body).unwrap();
    project
}

async fn office(client: &Client, path: &str) -> (u16, Value) {
    client.post_json(routes::FILES_OFFICE, &json!({ "root": "proj-a", "path": path })).await
}

/// Test 1: no converter configured gives an empty preview and the fixed note.
#[tokio::test]
async fn no_converter_gives_empty_preview_and_fixed_note() {
    let server = TestServer::start().await;
    let pid = tempfile::tempdir().unwrap();
    let _project = project_with_doc(&server, "ok", &pid.path().join("pid"), "");
    let client = Client::pair(&server).await;

    let (status, body) = office(&client, "report.docx").await;
    assert_eq!(status, 200);
    assert_eq!(body["html_or_text"], "");
    assert_eq!(body["note"], NO_CONVERTER);
}

/// Test 2: a configured converter's HTML comes back sanitised, with an empty note.
#[tokio::test]
async fn configured_converter_output_is_returned() {
    let bin = tempfile::tempdir().unwrap();
    let converter = install_converter(bin.path());
    let server = TestServer::start_with(TestOptions {
        settings: Some(converter_settings(&converter)),
        ..Default::default()
    })
    .await;
    let pid = tempfile::tempdir().unwrap();
    let _project = project_with_doc(&server, "ok", &pid.path().join("pid"), "");
    let client = Client::pair(&server).await;

    let (status, body) = office(&client, "report.docx").await;
    assert_eq!(status, 200);
    assert!(body["html_or_text"].as_str().unwrap().contains("<p>ok</p>"), "{body}");
    assert_eq!(body["note"], "");
}

/// Test 3: the converter inherits no environment (`HOME` is unset inside it).
#[tokio::test]
async fn converter_receives_no_inherited_environment() {
    let bin = tempfile::tempdir().unwrap();
    let converter = install_converter(bin.path());
    let server = TestServer::start_with(TestOptions {
        settings: Some(converter_settings(&converter)),
        ..Default::default()
    })
    .await;
    let pid = tempfile::tempdir().unwrap();
    let _project = project_with_doc(&server, "env", &pid.path().join("pid"), "");
    let client = Client::pair(&server).await;

    let (_, body) = office(&client, "report.docx").await;
    assert!(body["html_or_text"].as_str().unwrap().contains("unset"), "{body}");
}

/// Test 4: the converter gets a copy in a temporary directory, never the project file.
#[tokio::test]
async fn converter_receives_a_copy_not_the_project_file() {
    let bin = tempfile::tempdir().unwrap();
    let converter = install_converter(bin.path());
    let server = TestServer::start_with(TestOptions {
        settings: Some(converter_settings(&converter)),
        ..Default::default()
    })
    .await;
    let pid = tempfile::tempdir().unwrap();
    let project = project_with_doc(&server, "path", &pid.path().join("pid"), "");
    let client = Client::pair(&server).await;

    let (_, body) = office(&client, "report.docx").await;
    let html = body["html_or_text"].as_str().unwrap();
    let printed = html.trim_start_matches("<p>").trim_end_matches("</p>").trim();
    let temp = std::env::temp_dir();
    assert!(
        printed.starts_with(temp.to_str().unwrap()),
        "converter path {printed} is not under the temp area"
    );
    assert!(printed.contains("dirigent-office-"), "converter path {printed} is not the work directory");
    let project_root = std::fs::canonicalize(project.path()).unwrap();
    assert!(!printed.starts_with(project_root.to_str().unwrap()), "converter saw the project path");
}

/// Test 5: a converter that runs past 20 s is killed; the response is the failure note within 25 s.
#[tokio::test]
async fn timeout_kills_the_converter_and_answers_with_the_failure_note() {
    let bin = tempfile::tempdir().unwrap();
    let converter = install_converter(bin.path());
    let server = TestServer::start_with(TestOptions {
        settings: Some(converter_settings(&converter)),
        ..Default::default()
    })
    .await;
    let work = tempfile::tempdir().unwrap();
    let pidfile = work.path().join("pid");
    let _project = project_with_doc(&server, "sleep", &pidfile, "");
    let client = Client::pair(&server).await;

    let started = Instant::now();
    let (status, body) = office(&client, "report.docx").await;
    assert!(started.elapsed() < Duration::from_secs(25), "response took {:?}", started.elapsed());
    assert_eq!(status, 200);
    assert_eq!(body["note"], FAILED);
    assert_eq!(body["html_or_text"], "");

    let pid = std::fs::read_to_string(&pidfile).unwrap();
    let alive = Command::new("kill").args(["-0", pid.trim()]).status().unwrap().success();
    assert!(!alive, "converter process {} is still running", pid.trim());
}

/// Test 6: a converter exiting 3 gives the failure note; its stderr is capped for the log at 512 bytes.
#[tokio::test]
async fn failing_converter_gives_failure_note_and_capped_stderr_log() {
    let bin = tempfile::tempdir().unwrap();
    let converter = install_converter(bin.path());
    let server = TestServer::start_with(TestOptions {
        settings: Some(converter_settings(&converter)),
        ..Default::default()
    })
    .await;
    let pid = tempfile::tempdir().unwrap();
    // The fixture writes 2000 bytes to stderr and exits 3.
    let _project = project_with_doc(&server, "exit3", &pid.path().join("pid"), "");
    let client = Client::pair(&server).await;

    let (status, body) = office(&client, "report.docx").await;
    assert_eq!(status, 200);
    assert_eq!(body["note"], FAILED);
    assert_eq!(body["html_or_text"], "");

    // The log excerpt of stderr is capped: the helper the converter logs through keeps at most STDERR_CAP bytes.
    let excerpt = stderr_excerpt(&vec![b'E'; 2000]);
    assert_eq!(excerpt.len(), STDERR_CAP);
    assert_eq!(stderr_excerpt(b"short").len(), 5);
}

/// Test 7: converter HTML passes the sanitiser: no script element survives.
#[tokio::test]
async fn converter_html_is_sanitised() {
    let bin = tempfile::tempdir().unwrap();
    let converter = install_converter(bin.path());
    let server = TestServer::start_with(TestOptions {
        settings: Some(converter_settings(&converter)),
        ..Default::default()
    })
    .await;
    let pid = tempfile::tempdir().unwrap();
    let _project = project_with_doc(&server, "script", &pid.path().join("pid"), "");
    let client = Client::pair(&server).await;

    let (_, body) = office(&client, "report.docx").await;
    let html = body["html_or_text"].as_str().unwrap();
    assert!(!html.contains("script"), "{html}");
    assert!(html.contains("<p>y</p>"), "{html}");
}

/// A file whose kind is not Office is refused with 400 before any converter runs.
#[tokio::test]
async fn non_office_file_is_refused() {
    let bin = tempfile::tempdir().unwrap();
    let converter = install_converter(bin.path());
    let server = TestServer::start_with(TestOptions {
        settings: Some(converter_settings(&converter)),
        ..Default::default()
    })
    .await;
    let project = tempfile::tempdir().unwrap();
    server.app.files.register("proj-a", project.path()).unwrap();
    std::fs::write(project.path().join("notes.txt"), "plain").unwrap();
    let client = Client::pair(&server).await;

    let (status, _) = office(&client, "notes.txt").await;
    assert_eq!(status, 400);
}
