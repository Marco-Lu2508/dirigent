//! TERM8 acceptance tests 3 and 7 for `TerminalManager::shutdown_all`. The check is on the processes, not the registry:
//! each terminal writes the pids of its shell and of a background `sleep` to files, and the test reads `/proc` after
//! `shutdown_all`. A process counts as gone when its `/proc` entry is missing or it is a zombie (reaped by the actor).

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use dirigent_term::manager::{CreateRequest, ManagerConfig, TerminalManager};
use dirigent_types::SessionId;

const SHELL: &str = "/bin/sh";

/// Returns false (after printing why) when the test must be skipped: no `/bin/sh` and no `DIRIGENT_REQUIRE_PTY`.
fn can_run() -> bool {
    if Path::new(SHELL).exists() {
        return true;
    }
    assert!(
        std::env::var_os("DIRIGENT_REQUIRE_PTY").is_none(),
        "{SHELL} is absent but DIRIGENT_REQUIRE_PTY is set"
    );
    eprintln!("skipped: {SHELL} is absent and DIRIGENT_REQUIRE_PTY is unset");
    false
}

/// A fresh root directory under the cargo target tmp dir, unique per test.
fn root(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("term8-{name}"));
    // Start empty: pid files left by an earlier run would be read before the new shell rewrites them, and a stale
    // pid of a dead process makes the survivor check pass without testing anything.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

/// A `/bin/sh -c <script>` terminal in `root` for `session`.
fn sh_request(session: &SessionId, root: &Path, script: &str) -> CreateRequest {
    CreateRequest {
        session: session.clone(),
        project: None,
        root: root.to_path_buf(),
        cwd_rel: PathBuf::new(),
        program: SHELL.to_owned(),
        args: vec!["-c".to_owned(), script.to_owned()],
        sandbox: false,
        title: "sh".to_owned(),
        size: None,
    }
}

/// Reads a pid file written by the terminal, polling until it exists (or 5 s pass).
fn read_pid(path: &Path) -> i32 {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(text) = std::fs::read_to_string(path)
            && let Ok(pid) = text.trim().parse::<i32>()
        {
            return pid;
        }
        assert!(Instant::now() < deadline, "pid file {} never written", path.display());
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Whether the process is still running: its `/proc` entry exists and it is not a zombie.
fn alive(pid: i32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => {
            // The state is the first field after the parenthesised command name.
            let after = stat.rsplit_once(')').map_or("", |(_, rest)| rest.trim_start());
            !after.starts_with('Z')
        }
        Err(_) => false,
    }
}

/// Polls until none of `pids` is alive, or `limit` elapses. Returns the pids still alive at the end.
fn alive_after(pids: &[i32], limit: Duration) -> Vec<i32> {
    let deadline = Instant::now() + limit;
    loop {
        let still: Vec<i32> = pids.iter().copied().filter(|pid| alive(*pid)).collect();
        if still.is_empty() || Instant::now() >= deadline {
            return still;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Script that records the shell pid and the pid of a background `sleep 30` in files, then waits on it.
fn recording_script(dir: &Path, tag: &str, prefix: &str) -> String {
    let shell_file = dir.join(format!("{tag}-shell.pid"));
    let sleep_file = dir.join(format!("{tag}-sleep.pid"));
    format!(
        "{prefix}sleep 30 & echo $! > {sleep}; echo $$ > {shell}; wait",
        sleep = sleep_file.display(),
        shell = shell_file.display(),
    )
}

/// Test 3: two terminals, each with a shell and a background `sleep 30`. After `shutdown_all` all four processes are
/// gone within 3 s, and a second call returns without error.
#[tokio::test]
async fn test3_shutdown_all_stops_every_process_and_is_idempotent() {
    if !can_run() {
        return;
    }
    let mgr = TerminalManager::new(ManagerConfig::default());
    let session = SessionId::new("s-shutdown");
    let dir = root("shutdown-two");
    let a = mgr.create(sh_request(&session, &dir, &recording_script(&dir, "a", ""))).unwrap();
    let b = mgr.create(sh_request(&session, &dir, &recording_script(&dir, "b", ""))).unwrap();
    let _ = (a, b);
    let pids = [
        read_pid(&dir.join("a-shell.pid")),
        read_pid(&dir.join("a-sleep.pid")),
        read_pid(&dir.join("b-shell.pid")),
        read_pid(&dir.join("b-sleep.pid")),
    ];

    mgr.shutdown_all().await;
    let survivors = alive_after(&pids, Duration::from_secs(3));
    assert!(survivors.is_empty(), "processes still alive after shutdown_all: {survivors:?}");
    // Second call: nothing left, returns at once.
    mgr.shutdown_all().await;
}

/// Test 7 (`[M]`): a shell that ignores `SIGHUP` (and its `sleep`) must still be gone within 3 s. A `SIGHUP`-only
/// implementation leaves them alive and fails this test.
#[tokio::test]
async fn test7_shutdown_all_stops_a_child_that_ignores_sighup() {
    if !can_run() {
        return;
    }
    let mgr = TerminalManager::new(ManagerConfig::default());
    let session = SessionId::new("s-shutdown-hup");
    let dir = root("shutdown-trap");
    let script = recording_script(&dir, "t", "trap '' HUP; ");
    mgr.create(sh_request(&session, &dir, &script)).unwrap();
    let pids = [read_pid(&dir.join("t-shell.pid")), read_pid(&dir.join("t-sleep.pid"))];

    let started = Instant::now();
    mgr.shutdown_all().await;
    let took = started.elapsed();
    let survivors = alive_after(&pids, Duration::from_secs(3));
    assert!(survivors.is_empty(), "SIGHUP-ignoring processes survived shutdown_all: {survivors:?}");
    // The actors' own teardown also sends SIGKILL, so the processes die even when `shutdown_all` sends only SIGHUP;
    // the difference is time. `shutdown_all` itself must escalate to SIGKILL right after the 2 s SIGHUP grace period
    // (about 2.0 s). Without its own SIGKILL it waits the extra 1 s kill period for nothing and takes 3 s or more.
    assert!(
        took < Duration::from_millis(2_700),
        "shutdown_all took {took:?}: it did not escalate to SIGKILL after the SIGHUP grace period"
    );
}
