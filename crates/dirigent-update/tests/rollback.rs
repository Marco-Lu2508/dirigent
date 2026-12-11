//! Acceptance tests of the install, health check and rollback (plan P5 section PFP4, test 4 and rollback rules of D11).
#![allow(clippy::expect_used, clippy::unwrap_used)] // test code: a failed setup step should panic with its message

mod support;

use std::fs;
use std::path::Path;
use std::time::Duration;

use dirigent_update::apply::previous_path;
use dirigent_update::rollback::{ApplyStatus, apply_binary, health_check, restore_previous};

const OLD: &[u8] = b"old binary\n";
const NEW: &[u8] = b"new binary\n";

/// Lays out `current` (old bytes) and a staged file (new bytes) in a fresh temporary directory.
fn layout() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let current = dir.path().join("dirigent");
    let staged = dir.path().join("dirigent.new");
    fs::write(&current, OLD).expect("write current");
    fs::write(&staged, NEW).expect("write staged");
    (dir, current, staged)
}

#[test]
fn healthy_apply_installs_and_keeps_previous() {
    let (_dir, current, staged) = layout();
    let status = apply_binary(&current, &staged, &mut || true, Duration::from_secs(1)).expect("apply");
    assert_eq!(status, ApplyStatus::Applied);
    assert_eq!(fs::read(&current).expect("read current"), NEW);
    assert_eq!(fs::read(previous_path(&current)).expect("read previous"), OLD);
}

#[test]
fn failed_self_check_rolls_back() {
    // Acceptance 4: a binary whose health check fails is replaced by the previous one, status RolledBack.
    let (_dir, current, staged) = layout();
    let status = apply_binary(&current, &staged, &mut || false, Duration::from_millis(50)).expect("apply");
    match status {
        ApplyStatus::RolledBack { reason } => assert!(reason.contains("health check")),
        ApplyStatus::Applied => panic!("expected RolledBack, got Applied"),
    }
    assert_eq!(fs::read(&current).expect("read current"), OLD);
}

#[test]
fn interrupted_apply_leaves_old_binary_runnable() {
    // The staged file vanishes before the rename: apply fails and the old binary is still in place, unchanged.
    let (_dir, current, staged) = layout();
    fs::remove_file(&staged).expect("remove staged");
    let result = apply_binary(&current, &staged, &mut || true, Duration::from_secs(1));
    assert!(result.is_err());
    assert_eq!(fs::read(&current).expect("read current"), OLD);
}

#[test]
fn manual_restore_copies_previous_back() {
    let (_dir, current, staged) = layout();
    apply_binary(&current, &staged, &mut || true, Duration::from_secs(1)).expect("apply");
    restore_previous(&current).expect("restore");
    assert_eq!(fs::read(&current).expect("read current"), OLD);
}

#[test]
fn restore_without_previous_is_an_error() {
    let (_dir, current, _staged) = layout();
    assert!(restore_previous(&current).is_err());
}

/// A tiny shell script standing in for the installed binary: `--version` succeeds exactly when `exit_code` is 0.
#[cfg(unix)]
fn fake_binary(dir: &Path, exit_code: i32) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let binary = dir.join("fake-dirigent");
    fs::write(&binary, format!("#!/bin/sh\nexit {exit_code}\n")).expect("write fake binary");
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).expect("chmod fake binary");
    binary
}

/// Creates a real store database at `path` and returns it.
#[cfg(unix)]
fn real_database(path: &Path) -> std::path::PathBuf {
    let store = dirigent_store::Store::open(path).expect("open store");
    store.set_setting("marker", &serde_json::json!("healthy")).expect("setting");
    drop(store);
    path.to_path_buf()
}

#[cfg(unix)]
#[test]
fn health_check_opens_the_database_for_real() {
    let dir = tempfile::tempdir().expect("tempdir");
    let database = real_database(&dir.path().join("dirigent.sqlite3"));
    assert!(
        health_check(&fake_binary(dir.path(), 0), &database),
        "starting binary + real database must pass"
    );
    assert!(!health_check(&fake_binary(dir.path(), 3), &database), "a binary that fails --version must fail");
}

#[cfg(unix)]
#[test]
fn health_check_refuses_a_corrupt_database_even_when_the_binary_starts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let database = dir.path().join("dirigent.sqlite3");
    fs::write(&database, b"not a database").expect("write garbage");
    assert!(!health_check(&fake_binary(dir.path(), 0), &database));
    assert!(!health_check(&fake_binary(dir.path(), 0), &dir.path().join("missing.sqlite3")));
}
