//! `--help` acceptance tests (PI19 acceptance test 1): each help screen exits 0 and lists its flags.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_dirigent-cli")).args(args).output().unwrap()
}

fn assert_help(args: &[&str], flags: &[&str]) {
    let out = run(args);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_eq!(out.status.code(), Some(0), "{args:?} exit status, stdout: {stdout}");
    for flag in flags {
        assert!(stdout.contains(flag), "{args:?} help does not list {flag}:\n{stdout}");
    }
}

#[test]
fn top_level_help_exits_zero_and_lists_global_flags() {
    assert_help(
        &["--help"],
        &["--url", "--token-file", "ask", "attach", "version", "DIRIGENT_URL", "DIRIGENT_TOKEN"],
    );
}

#[test]
fn ask_help_exits_zero_and_lists_every_flag() {
    assert_help(&["ask", "--help"], &["--agent", "--session", "--model", "--json", "--auto-deny", "PROMPT"]);
}

#[test]
fn attach_help_exits_zero_and_lists_every_flag() {
    assert_help(&["attach", "--help"], &["SESSION", "--from", "--json"]);
}

#[test]
fn help_names_the_client_binary() {
    let out = run(&["--help"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("Usage: dirigent-cli"), "stdout: {stdout}");
    assert!(!stdout.contains("Usage: dirigent "), "stdout: {stdout}");
}
