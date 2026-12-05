//! Acceptance tests 1 to 6 of GIT5: environment, leading arguments, timeout, output cap,
//! concurrency limit and the classification of stderr.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::time::{Duration, Instant};

use dirigent_git::testkit::run_for_tests;
use dirigent_git::{GitConfig, GitError, GitRunner};
use support::{config_for, runner_with, scratch, shim};
use tempfile::TempDir;

/// Environment keys the runner passes to git, read-only call (acceptance test 1).
const ALLOWED_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "GIT_CONFIG_NOSYSTEM",
    "GIT_CONFIG_GLOBAL",
    "LC_ALL",
    "LANG",
    "GIT_TERMINAL_PROMPT",
    "GIT_ASKPASS",
    "GIT_PAGER",
    "GIT_EDITOR",
    "GIT_LITERAL_PATHSPECS",
    "GIT_OPTIONAL_LOCKS",
];

/// Leading flags that every call carries (security rule 4).
const BASE_FLAGS: &[&str] = &[
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.pager=cat",
    "-c",
    "diff.external=",
    "-c",
    "credential.helper=",
    "-c",
    "protocol.ext.allow=never",
];

#[tokio::test]
async fn run_clears_the_environment() {
    let work = TempDir::new().unwrap();
    let out = scratch(work.path(), "env.txt");
    // The shell exports PWD by itself; the runner never passes it, so it is removed before `env` runs.
    let s = shim(&format!("unset PWD\nenv > '{out}'"));
    let runner = runner_with(&s.program, s.dir.path(), 4);
    let result =
        run_for_tests(&runner, work.path(), &["status"], Duration::from_secs(10), 1 << 20).await.unwrap();
    assert_eq!(result.code, Some(0));
    let text = std::fs::read_to_string(&out).unwrap();
    let mut keys: Vec<&str> = text.lines().filter_map(|l| l.split_once('=').map(|(k, _)| k)).collect();
    keys.sort_unstable();
    let mut expected: Vec<&str> = ALLOWED_ENV.to_vec();
    if std::env::var_os("TMPDIR").is_some() {
        expected.push("TMPDIR");
    }
    expected.sort_unstable();
    assert_eq!(keys, expected);
}

/// Runs a shim that records its arguments and returns them with the working directory used.
async fn argv_seen(run_hooks: bool, trust: bool) -> (Vec<String>, String) {
    let work = TempDir::new().unwrap();
    let out = scratch(work.path(), "argv.txt");
    let s = shim(&format!("printf '%s\\n' \"$@\" > '{out}'"));
    let cfg = GitConfig { run_hooks, trust_foreign_owner: trust, ..config_for(&s.program, s.dir.path()) };
    let runner = GitRunner::new(cfg);
    run_for_tests(&runner, work.path(), &["status"], Duration::from_secs(10), 1 << 20).await.unwrap();
    let lines = std::fs::read_to_string(&out).unwrap().lines().map(str::to_string).collect();
    (lines, work.path().to_string_lossy().into_owned())
}

/// The expected argument vector: base flags, the given middle flags, then `status`.
fn expected(middle: &[&str]) -> Vec<String> {
    BASE_FLAGS
        .iter()
        .chain(middle.iter())
        .chain(std::iter::once(&"status"))
        .map(|s| (*s).to_string())
        .collect()
}

#[tokio::test]
async fn leading_arguments_follow_the_policy() {
    let (plain, _) = argv_seen(true, false).await;
    assert_eq!(plain, expected(&[]));

    let (no_hooks, _) = argv_seen(false, false).await;
    assert_eq!(no_hooks, expected(&["-c", "core.hooksPath=/dev/null"]));

    let (trusted, cwd) = argv_seen(true, true).await;
    let safe = format!("safe.directory={cwd}");
    assert_eq!(trusted, expected(&["-c", safe.as_str()]));
}

/// True when no process with this pid exists any more (kill(pid, 0) fails).
fn gone(pid: i32) -> bool {
    match rustix::process::Pid::from_raw(pid) {
        Some(p) => rustix::process::test_kill_process(p).is_err(),
        None => true,
    }
}

#[tokio::test]
async fn timeout_kills_the_process_group() {
    let work = TempDir::new().unwrap();
    let pidfile = scratch(work.path(), "pid.txt");
    let s = shim(&format!("sleep 30 &\necho $! > '{pidfile}'\nwait"));
    let runner = runner_with(&s.program, s.dir.path(), 4);
    let started = Instant::now();
    let err = run_for_tests(&runner, work.path(), &["status"], Duration::from_millis(200), 1 << 20)
        .await
        .unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(2), "timeout took {:?}", started.elapsed());
    assert!(matches!(err, GitError::Timeout { ref command } if command == "status"), "got {err:?}");

    let pid: i32 = std::fs::read_to_string(&pidfile).unwrap().trim().parse().unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !gone(pid) && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(gone(pid), "process {pid} survived the timeout");
}

#[tokio::test]
async fn output_is_capped_without_deadlock() {
    let work = TempDir::new().unwrap();
    let s = shim("head -c 10485760 /dev/zero");
    let runner = runner_with(&s.program, s.dir.path(), 4);
    let out =
        run_for_tests(&runner, work.path(), &["status"], Duration::from_secs(20), 1 << 20).await.unwrap();
    assert_eq!(out.code, Some(0));
    assert!(out.truncated);
    assert_eq!(out.stdout.len(), 1 << 20);
}

#[tokio::test]
async fn concurrency_is_bounded_by_the_semaphore() {
    let work = TempDir::new().unwrap();
    let log = scratch(work.path(), "log.txt");
    // Each append is a single short write, which O_APPEND keeps whole across processes.
    let s = shim(&format!("echo S >> '{log}'\nsleep 0.3\necho E >> '{log}'"));
    let runner = runner_with(&s.program, s.dir.path(), 2);
    let started = Instant::now();
    let mut handles = Vec::new();
    for _ in 0..6 {
        let r = std::sync::Arc::clone(&runner);
        let w = work.path().to_path_buf();
        handles.push(tokio::spawn(async move {
            run_for_tests(&r, &w, &["status"], Duration::from_secs(10), 1024).await
        }));
    }
    for h in handles {
        h.await.unwrap().unwrap();
    }
    assert!(started.elapsed() >= Duration::from_millis(900), "elapsed {:?}", started.elapsed());

    let text = std::fs::read_to_string(&log).unwrap();
    let (mut running, mut peak, mut starts) = (0i32, 0i32, 0);
    for line in text.lines() {
        match line {
            "S" => {
                starts += 1;
                running += 1;
                peak = peak.max(running);
            }
            "E" => running -= 1,
            other => panic!("unexpected log line {other:?}"),
        }
    }
    assert_eq!(starts, 6);
    assert_eq!(peak, 2, "the limit of two must be reached and never exceeded");
}

#[test]
fn from_stderr_classifies_known_texts() {
    let dubious =
        GitError::from_stderr("status", Some(128), "fatal: detected dubious ownership in repository");
    assert!(matches!(dubious, GitError::Dubious));

    let not_repo = GitError::from_stderr("status", Some(128), "fatal: not a git repository (or any parent)");
    assert!(matches!(not_repo, GitError::NotARepo));

    let locked =
        GitError::from_stderr("add", Some(128), "fatal: Unable to create '/x/.git/index.lock': File exists.");
    assert!(matches!(locked, GitError::Conflict(ref m) if m == "another git process is running"));

    let other = GitError::from_stderr("add", Some(1), "error: pathspec 'x' did not match");
    assert!(matches!(other, GitError::Failed { ref command, code: Some(1), .. } if command == "add"));
}

#[test]
fn from_stderr_never_keeps_credentials() {
    let err = GitError::from_stderr(
        "fetch",
        Some(128),
        "fatal: unable to access 'https://user:secret@example.invalid/x.git/'",
    );
    let GitError::Failed { stderr, .. } = err else {
        panic!("expected Failed");
    };
    assert!(!stderr.contains("secret"), "credential kept: {stderr}");
    assert!(stderr.contains("https://example.invalid/x.git/"), "host lost: {stderr}");
}
