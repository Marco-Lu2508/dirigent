//! Exit-code and argument-parsing tests (PI15 acceptance tests 6 and 8).
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::process::Command;

#[path = "../src/exit.rs"]
mod exit;

use exit::Exit;

// Test 6: the stable numbers of D9, all five listed.
#[test]
fn exit_codes_are_stable() {
    assert_eq!(Exit::Completed as u8, 0);
    assert_eq!(Exit::AgentError as u8, 1);
    assert_eq!(Exit::Usage as u8, 2);
    assert_eq!(Exit::Unreachable as u8, 3);
    assert_eq!(Exit::PermissionDenied as u8, 4);
}

// Test 8: the parser rejects `--token`; the token never becomes a command-line argument (D10).
#[test]
fn token_flag_is_rejected_by_parser() {
    let secret = "test-token-0000";
    let out = Command::new(env!("CARGO_BIN_EXE_dirigent-cli"))
        .args(["--token", secret, "version"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(Exit::Usage as i32));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("--token"), "stderr: {stderr}");
    assert!(!stderr.contains(secret), "stderr leaked the value: {stderr}");
}

#[test]
fn version_prints_and_completes() {
    let out = Command::new(env!("CARGO_BIN_EXE_dirigent-cli")).arg("version").output().unwrap();
    assert_eq!(out.status.code(), Some(Exit::Completed as i32));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.starts_with("dirigent-cli "), "stdout: {stdout}");
}
