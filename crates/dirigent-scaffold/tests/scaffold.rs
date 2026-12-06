//! Acceptance tests of PFP5: name checks, containment, symlink refusal, `{{name}}` substitution only.

#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

use dirigent_scaffold::{ScaffoldError, list_templates, render, scaffold};

/// The bundled templates of this repository.
fn templates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates")
}

#[test]
fn web_static_creates_named_page_inside_workspace_only() {
    let ws = tempfile::tempdir().expect("tempdir");
    let target = scaffold(ws.path(), Path::new(""), &templates(), "web-static", "demo").expect("scaffold");
    assert_eq!(target, fs::canonicalize(ws.path()).expect("canon").join("demo"));
    let index = fs::read_to_string(target.join("index.html")).expect("index.html");
    assert!(index.contains("demo"));
    assert!(!target.join("template.toml").exists());
    // Only the new directory was added to the workspace.
    let entries: Vec<_> = fs::read_dir(ws.path()).expect("read").map(|e| e.expect("e").file_name()).collect();
    assert_eq!(entries.len(), 1);
}

#[test]
fn invalid_name_creates_nothing() {
    let ws = tempfile::tempdir().expect("tempdir");
    let err = scaffold(ws.path(), Path::new(""), &templates(), "web-static", "../escape").unwrap_err();
    assert!(matches!(err, ScaffoldError::InvalidName));
    assert_eq!(fs::read_dir(ws.path()).expect("read").count(), 0);
}

#[test]
fn name_charset_and_length_are_enforced() {
    assert!(dirigent_scaffold::validate_name("a-b-9").is_ok());
    assert!(dirigent_scaffold::validate_name("").is_err());
    assert!(dirigent_scaffold::validate_name("Upper").is_err());
    assert!(dirigent_scaffold::validate_name("a/b").is_err());
    assert!(dirigent_scaffold::validate_name(&"a".repeat(65)).is_err());
    assert!(dirigent_scaffold::validate_name(&"a".repeat(64)).is_ok());
}

#[cfg(unix)]
#[test]
fn symlinked_parent_is_refused() {
    let ws = tempfile::tempdir().expect("tempdir");
    let outside = tempfile::tempdir().expect("outside");
    std::os::unix::fs::symlink(outside.path(), ws.path().join("link")).expect("symlink");
    let err = scaffold(ws.path(), Path::new("link"), &templates(), "web-static", "demo").unwrap_err();
    assert!(matches!(err, ScaffoldError::Symlink));
    assert_eq!(fs::read_dir(outside.path()).expect("read").count(), 0);
}

#[test]
fn parent_outside_workspace_is_refused() {
    let ws = tempfile::tempdir().expect("tempdir");
    let outside = tempfile::tempdir().expect("outside");
    let err = scaffold(ws.path(), outside.path(), &templates(), "web-static", "demo").unwrap_err();
    assert!(matches!(err, ScaffoldError::OutsideWorkspace));
}

#[test]
fn existing_target_is_not_overwritten() {
    let ws = tempfile::tempdir().expect("tempdir");
    fs::create_dir(ws.path().join("demo")).expect("mkdir");
    fs::write(ws.path().join("demo/index.html"), "keep").expect("write");
    let err = scaffold(ws.path(), Path::new(""), &templates(), "web-static", "demo").unwrap_err();
    assert!(matches!(err, ScaffoldError::Exists));
    assert_eq!(fs::read_to_string(ws.path().join("demo/index.html")).expect("read"), "keep");
}

#[test]
fn unknown_template_is_refused() {
    let ws = tempfile::tempdir().expect("tempdir");
    let err = scaffold(ws.path(), Path::new(""), &templates(), "../etc", "demo").unwrap_err();
    assert!(matches!(err, ScaffoldError::UnknownTemplate));
}

#[test]
fn template_list_contains_both_bundled_templates() {
    let items = list_templates(&templates()).expect("list");
    let ids: Vec<&str> = items.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, vec!["rust-bin", "web-static"]);
}

#[test]
fn other_braces_stay_literal() {
    // Deliberate-break target: a broken renderer that substitutes every `{{...}}` would fail this test.
    let out = render::render_text("{{env.HOME}} and {{name}}", "demo");
    assert_eq!(out, "{{env.HOME}} and demo");
}

#[test]
#[ignore = "runs cargo check on the generated project; run in CI's dedicated job"]
fn rust_bin_generated_project_checks() {
    let ws = tempfile::tempdir().expect("tempdir");
    let target = scaffold(ws.path(), Path::new(""), &templates(), "rust-bin", "demo").expect("scaffold");
    let status =
        std::process::Command::new("cargo").arg("check").current_dir(&target).status().expect("cargo");
    assert!(status.success());
}
