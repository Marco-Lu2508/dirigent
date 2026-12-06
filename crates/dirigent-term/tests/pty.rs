//! Acceptance tests 1 to 6 of TERM3: PTY spawn, I/O, resize, process-group signals and spawn errors.
//! Test 7 (the mutation check) is run by hand and recorded in the commit body; it is not a test in this file.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use dirigent_term::TermError;
use dirigent_term::spawn::{PtyChild, SpawnSpec, spawn_pty};
use dirigent_types::TermSize;
use rustix::process::Signal;

const SHELL: &str = "/bin/sh";

/// Returns false (after printing why) when the test must be skipped: no `/bin/sh` and no `DIRIGENT_REQUIRE_PTY`.
fn can_run() -> bool {
    if std::path::Path::new(SHELL).exists() {
        return true;
    }
    assert!(
        std::env::var_os("DIRIGENT_REQUIRE_PTY").is_none(),
        "{SHELL} is absent but DIRIGENT_REQUIRE_PTY is set"
    );
    eprintln!("skipped: {SHELL} is absent and DIRIGENT_REQUIRE_PTY is unset");
    false
}

fn size(cols: u16, rows: u16) -> TermSize {
    TermSize { cols, rows }
}

/// A spec with only `PATH` in the environment, as the real session will start it.
fn spec(program: &str, args: &[&str]) -> SpawnSpec {
    SpawnSpec {
        program: program.to_owned(),
        args: args.iter().map(|a| (*a).to_owned()).collect(),
        cwd: PathBuf::from("/"),
        env: vec![("PATH".to_owned(), "/usr/bin:/bin".to_owned())],
        size: size(80, 24),
    }
}

/// Reads until end of file, failing the test if that takes longer than `limit`.
async fn read_to_eof(child: &mut PtyChild, limit: Duration) -> Vec<u8> {
    let deadline = Instant::now() + limit;
    let mut out = Vec::new();
    let mut buf = vec![0_u8; 16 * 1024];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let n = tokio::time::timeout(left, child.read(&mut buf))
            .await
            .expect("read timed out")
            .expect("read failed");
        if n == 0 {
            return out;
        }
        out.extend_from_slice(&buf[..n]);
    }
}

/// Polls `try_wait` until the child is reaped or `limit` elapses.
async fn wait_exit(child: &mut PtyChild, limit: Duration) -> Option<i32> {
    let deadline = Instant::now() + limit;
    loop {
        if let Some(code) = child.try_wait() {
            return Some(code);
        }
        if Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// True when `pid` is a zombie or has already gone (its `/proc` entry is missing).
fn is_zombie_or_gone(pid: u32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat.rsplit(')').next().and_then(|rest| rest.trim_start().chars().next()) == Some('Z'),
        Err(_) => true,
    }
}

/// Live (not zombie, not gone) members of the process group `pgid`, listed with `pgrep -g`.
fn live_group_members(pgid: u32) -> Vec<u32> {
    let out =
        std::process::Command::new("pgrep").arg("-g").arg(pgid.to_string()).output().expect("pgrep runs");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| line.trim().parse::<u32>().ok())
        .filter(|pid| !is_zombie_or_gone(*pid))
        .collect()
}

/// Test 1: the output of `printf hello` arrives, then EOF, and the exit code is 0.
#[tokio::test]
async fn t1_output_reaches_eof_and_exit_code_is_zero() {
    if !can_run() {
        return;
    }
    let mut child = spawn_pty(&spec(SHELL, &["-c", "printf hello"])).unwrap();
    let out = read_to_eof(&mut child, Duration::from_secs(10)).await;
    assert_eq!(out, b"hello");
    assert_eq!(wait_exit(&mut child, Duration::from_secs(5)).await, Some(0));
}

/// Test 2: bytes written to the terminal reach the shell, which prints the sum.
/// `PS1` is emptied so the prompt does not share a line with the result.
#[tokio::test]
async fn t2_written_input_reaches_the_shell() {
    if !can_run() {
        return;
    }
    let mut sp = spec(SHELL, &[]);
    sp.env.push(("PS1".to_owned(), String::new()));
    let mut child = spawn_pty(&sp).unwrap();
    child.write_all(b"echo $((2+3))\nexit\n").await.unwrap();
    let out = read_to_eof(&mut child, Duration::from_secs(10)).await;
    let text = String::from_utf8_lossy(&out);
    assert!(text.lines().any(|line| line.trim() == "5"), "output: {text:?}");
}

/// Test 3: a resize before the child reads its size is what `stty size` reports (rows first, then cols).
#[tokio::test]
async fn t3_resize_is_visible_to_the_child() {
    if !can_run() {
        return;
    }
    let mut child = spawn_pty(&spec(SHELL, &["-c", "read _; stty size"])).unwrap();
    child.resize(size(100, 30)).unwrap();
    child.write_all(b"\n").await.unwrap();
    let out = read_to_eof(&mut child, Duration::from_secs(10)).await;
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("30 100"), "output: {text:?}");
}

/// Test 4: SIGTERM to the group ends `sleep 30` within 2 s, and the exit code is 143 (15 + 128).
#[tokio::test]
async fn t4_signal_group_terminates_the_child_with_143() {
    if !can_run() {
        return;
    }
    let mut child = spawn_pty(&spec(SHELL, &["-c", "sleep 30"])).unwrap();
    child.signal_group(Signal::TERM).unwrap();
    assert_eq!(wait_exit(&mut child, Duration::from_secs(2)).await, Some(143));
}

/// Test 5: SIGKILL to the group also kills a background `sleep 30` started by the child. The job runs with
/// `trap '' HUP` so that the shell's own exit does not end it by SIGHUP first.
#[tokio::test]
async fn t5_signal_group_kills_background_jobs() {
    if !can_run() {
        return;
    }
    let child = spawn_pty(&spec(SHELL, &["-c", "trap '' HUP; sleep 30 & wait"])).unwrap();
    let pgid = child.pid();

    // Wait until the shell and its background sleep are both in the group.
    let deadline = Instant::now() + Duration::from_secs(5);
    while live_group_members(pgid).len() < 2 {
        assert!(Instant::now() < deadline, "background job did not start");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    child.signal_group(Signal::KILL).unwrap();

    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let alive = live_group_members(pgid);
        if alive.is_empty() {
            break;
        }
        assert!(Instant::now() < deadline, "group members still alive: {alive:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Test 6: a program that does not exist is an error of kind `Spawn`, not a panic.
#[tokio::test]
async fn t6_missing_program_is_a_spawn_error() {
    match spawn_pty(&spec("/nonexistent/dirigent-term-no-such-program", &[])) {
        Err(TermError::Spawn(_)) => {}
        Err(other) => panic!("expected TermError::Spawn, got {other:?}"),
        Ok(_) => panic!("spawn of a missing program succeeded"),
    }
}
