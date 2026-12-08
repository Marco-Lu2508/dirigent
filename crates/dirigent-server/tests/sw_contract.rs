//! Contract tests of the service worker `crates/dirigent-ui/sw.js` (ADR 0006). The worker is checked by string search;
//! no JavaScript runtime runs here.
#![allow(clippy::expect_used, clippy::unwrap_used, missing_docs)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn worker_source() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../dirigent-ui/sw.js");
    std::fs::read_to_string(path).expect("sw.js is readable")
}

fn adr_source() -> String {
    let path = repo_root().join("docs/adr/0006-service-worker.md");
    std::fs::read_to_string(path).expect("ADR 0006 is readable")
}

#[test]
fn positive_control_worker_is_non_empty_and_handles_push() {
    let src = worker_source();
    assert_ne!(src, "");
    assert!(src.contains("push"));
}

#[test]
fn worker_has_no_fetch_listener() {
    assert!(!worker_source().contains("addEventListener('fetch'"));
}

#[test]
fn worker_has_no_fetch_listener_double_quoted() {
    assert!(!worker_source().contains("addEventListener(\"fetch\""));
}

#[test]
fn worker_has_no_caches_api() {
    assert!(!worker_source().contains("caches."));
}

#[test]
fn worker_has_no_import_scripts() {
    assert!(!worker_source().contains("importScripts"));
}

#[test]
fn worker_has_no_eval() {
    assert!(!worker_source().contains("eval("));
}

#[test]
fn worker_has_no_new_function() {
    assert!(!worker_source().contains("new Function"));
}

#[test]
fn worker_has_no_string_timers() {
    let src = worker_source();
    assert!(!src.contains("setTimeout(\""));
    assert!(!src.contains("setTimeout('"));
    assert!(!src.contains("setInterval(\""));
    assert!(!src.contains("setInterval('"));
}

#[test]
fn worker_has_no_inner_html() {
    assert!(!worker_source().contains("innerHTML"));
}

#[test]
fn worker_registers_push_and_notification_click() {
    let src = worker_source();
    assert!(src.contains("addEventListener('push'"));
    assert!(src.contains("addEventListener('notificationclick'"));
}

#[test]
fn worker_has_fixed_fallback_title_and_try_block() {
    let src = worker_source();
    assert!(src.contains("FALLBACK_TITLE"));
    assert!(src.contains("try {"));
}

#[test]
fn worker_validates_session_fragment() {
    assert!(worker_source().contains("[A-Za-z0-9_-]{1,64}"));
}

#[test]
fn adr_headings_are_in_contract_order() {
    let adr = adr_source();
    let headings: Vec<&str> = adr.lines().filter_map(|line| line.strip_prefix("## ")).collect();
    assert_eq!(headings, ["Context", "Decision", "Consequences", "Alternatives"]);
}

#[test]
fn payload_fixture_fields_match_server_contract() {
    let fixture = r#"{"title":"x","body":"y","session":"abc-123"}"#;
    let value: serde_json::Value = serde_json::from_str(fixture).expect("fixture parses");
    let mut keys: Vec<&str> = value.as_object().expect("object").keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["body", "session", "title"]);

    // The worker reads the same three fields.
    let src = worker_source();
    assert!(src.contains("data.title"));
    assert!(src.contains("data.body"));
    assert!(src.contains("data.session"));

    // The sender in dirigent-sched serializes the same names.
    let sched = std::fs::read_to_string(repo_root().join("crates/dirigent-sched/src/notify.rs"))
        .expect("notify.rs is readable");
    assert!(sched.contains("rename = \"body\""));
    assert!(sched.contains("session: &'a str"));
    assert!(sched.contains("title: &'a str"));
}

#[test]
fn only_js_file_added_by_p3_is_the_worker() {
    let root = repo_root();
    let Ok(out) = Command::new("git")
        .args(["ls-files", "--cached", "--others", "--exclude-standard"])
        .current_dir(&root)
        .output()
    else {
        eprintln!("skipped: git is not on PATH");
        return;
    };
    assert!(out.status.success(), "git ls-files failed");
    let mut js_files: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|line| Path::new(line).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("js")))
        .map(str::to_owned)
        .collect();
    js_files.sort_unstable();
    js_files.dedup();
    assert_eq!(js_files, ["crates/dirigent-ui/sw.js"]);
}
