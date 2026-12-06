//! Acceptance tests 1 to 6 of TERM6: limit helpers, the output throttle, reaping with a fake clock, and the
//! per-session limit through the manager. Test 7 (the mutation check) is run by hand and recorded in the commit body.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use dirigent_term::TermError;
use dirigent_term::limits::{Throttle, check_create, check_input};
use dirigent_term::manager::{ClientId, CreateRequest, ManagerConfig, TerminalManager};
use dirigent_types::{SessionId, TerminalEvent, TerminalId, TerminalState};
use tokio::sync::broadcast::error::TryRecvError;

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

fn sid(name: &str) -> SessionId {
    SessionId::new(name)
}

/// A fresh root directory under the cargo target tmp dir, unique per test.
fn root(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("term6-{name}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

/// A `/bin/sh` request in the session's root with the given arguments.
fn request(session: &SessionId, root: &Path, args: &[&str]) -> CreateRequest {
    CreateRequest {
        session: session.clone(),
        project: None,
        root: root.to_path_buf(),
        cwd_rel: PathBuf::new(),
        program: SHELL.to_owned(),
        args: args.iter().map(|a| (*a).to_owned()).collect(),
        sandbox: false,
        title: "sh".to_owned(),
        size: None,
    }
}

/// Test 1: `check_create(8, 0)` is the per-session limit; `(7, 63)` is allowed; `(0, 64)` is the total limit.
#[test]
fn t1_create_limits_by_session_and_total() {
    assert!(matches!(check_create(8, 0), Err(TermError::Limit("per session"))));
    assert!(check_create(7, 63).is_ok());
    assert!(matches!(check_create(0, 64), Err(TermError::Limit("total"))));
}

/// Test 2: input of exactly 64 KiB is accepted; one byte more is the input limit.
#[test]
fn t2_input_size_limit() {
    assert!(check_input(64 * 1024).is_ok());
    assert!(matches!(check_input(64 * 1024 + 1), Err(TermError::Limit("input"))));
}

/// Test 3: 32 MiB at 16 MiB/s pauses at least 1 s; one byte taken after that pause pauses for nothing.
#[test]
fn t3_throttle_pauses_after_burst_and_recovers() {
    let mib = 1024 * 1024;
    let t0 = Instant::now();
    let mut throttle = Throttle::new(16 * mib as u64, t0);
    let pause = throttle.take(32 * mib, t0);
    assert!(pause >= Duration::from_secs(1), "pause was {pause:?}");
    assert_eq!(throttle.take(1, t0 + pause), Duration::ZERO);
}

/// Test 4: an exited terminal with no client is reaped 30 min later; with a client attached it is kept.
#[tokio::test]
async fn t4_exited_terminal_is_reaped_only_without_client() {
    if !can_run() {
        return;
    }
    let mgr = TerminalManager::new(ManagerConfig::default());
    let s = sid("s1");
    let r = root("t4");
    let gone = mgr.create(request(&s, &r, &["-c", "exit 0"])).unwrap();
    let kept = mgr.create(request(&s, &r, &["-c", "exit 0"])).unwrap();
    let _rx = mgr.attach(&s, &kept.id, ClientId(1)).unwrap();
    wait_exited(&mgr, &s, &gone.id).await;
    wait_exited(&mgr, &s, &kept.id).await;

    let later = Instant::now() + Duration::from_mins(30);
    let closed = mgr.reap(later).await;
    assert_eq!(closed, vec![gone.id.clone()]);
    assert!(mgr.info(&s, &gone.id).is_err());
    assert!(mgr.info(&s, &kept.id).is_ok());
    mgr.close(&s, &kept.id).await.unwrap();
}

/// Test 5: a live terminal with no client is closed 24 h later, and its subscriber receives `Closed`.
#[tokio::test]
async fn t5_live_terminal_without_client_is_closed_after_24h() {
    if !can_run() {
        return;
    }
    let mgr = TerminalManager::new(ManagerConfig::default());
    let s = sid("s1");
    let info = mgr.create(request(&s, &root("t5"), &["-c", "sleep 100"])).unwrap();
    let mut rx = mgr.attach(&s, &info.id, ClientId(1)).unwrap();
    mgr.detach(&s, &info.id, ClientId(1)).unwrap();

    // Not yet: a fresh detach was just recorded.
    assert_eq!(mgr.reap(Instant::now()).await, Vec::<TerminalId>::new());

    let later = Instant::now() + Duration::from_hours(24);
    let closed = mgr.reap(later).await;
    assert_eq!(closed, vec![info.id.clone()]);
    assert!(matches!(mgr.info(&s, &info.id), Err(TermError::NotFound)));

    let mut saw_closed = false;
    loop {
        match rx.try_recv() {
            Ok(TerminalEvent::Closed(id)) if id == info.id => saw_closed = true,
            Ok(_) | Err(TryRecvError::Lagged(_)) => {}
            Err(TryRecvError::Empty | TryRecvError::Closed) => break,
        }
    }
    assert!(saw_closed, "no Closed event after reap");
}

/// Test 6: a session may hold 8 terminals; the ninth create through the manager returns the per-session limit.
#[tokio::test]
async fn t6_ninth_terminal_in_one_session_is_refused() {
    if !can_run() {
        return;
    }
    let mgr = TerminalManager::new(ManagerConfig::default());
    let s = sid("s1");
    let r = root("t6");
    let mut ids = Vec::new();
    for _ in 0..8 {
        ids.push(mgr.create(request(&s, &r, &["-c", "sleep 30"])).unwrap().id);
    }
    let ninth = mgr.create(request(&s, &r, &["-c", "sleep 30"]));
    assert!(matches!(ninth, Err(TermError::Limit("per session"))), "{ninth:?}");
    for id in &ids {
        mgr.close(&s, id).await.unwrap();
    }
    assert_eq!(mgr.list(&s).len(), 0);
}

/// Polls until the terminal reports `Exited`.
async fn wait_exited(mgr: &TerminalManager, s: &SessionId, id: &dirigent_types::TerminalId) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !matches!(mgr.info(s, id), Ok(info) if info.state == TerminalState::Exited) {
        assert!(Instant::now() < deadline, "terminal did not exit");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
