//! Acceptance tests 1 to 6 of TERM5 for the terminal manager, plus the design claims of the actor loop: closing and
//! dropping the manager stop the child, a slow subscriber does not block the actor, and the limits hold.
//! Test 7 (the mutation check) is run by hand and recorded in the commit body; it is not a test in this file.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use dirigent_term::TermError;
use dirigent_term::emulator::GridPoint;
use dirigent_term::manager::{ClientId, CreateRequest, ManagerConfig, TerminalManager};
use dirigent_types::{
    SessionId, TermFrame, TermSize, TerminalEvent, TerminalId, TerminalInfo, TerminalState,
};
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::TryRecvError;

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

fn sid(name: &str) -> SessionId {
    SessionId::new(name)
}

/// A fresh root directory under the cargo target tmp dir, unique per test.
fn root(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("term5-{name}"));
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

/// Text of one frame: the runs of each row, rows joined with newlines.
fn frame_text(frame: &TermFrame) -> String {
    frame
        .rows
        .iter()
        .map(|row| row.runs.iter().map(|run| run.text.as_str()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Text of every frame the ring still holds (from sequence 0), joined. Empty when the ring is empty.
fn screen_text(mgr: &TerminalManager, session: &SessionId, id: &TerminalId) -> String {
    mgr.frames_since(session, id, 0)
        .unwrap()
        .unwrap_or_default()
        .iter()
        .map(frame_text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Polls `cond` every 20 ms until it holds; fails with `what` after `limit`.
async fn wait_for(limit: Duration, what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + limit;
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Waits until the terminal reports `Exited`, then returns its exit code.
async fn wait_exited(
    mgr: &TerminalManager,
    session: &SessionId,
    id: &TerminalId,
    limit: Duration,
) -> Option<i32> {
    wait_for(
        limit,
        "terminal to exit",
        || matches!(mgr.info(session, id), Ok(info) if info.state == TerminalState::Exited),
    )
    .await;
    mgr.info(session, id).unwrap().exit_code
}

/// Receives events from `rx` until a frame contains `needle`; returns every frame received, in order.
async fn frames_until(rx: &mut broadcast::Receiver<TerminalEvent>, needle: &str) -> Vec<TermFrame> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut out = Vec::new();
    loop {
        assert!(Instant::now() < deadline, "no frame containing {needle:?}");
        match rx.try_recv() {
            Ok(TerminalEvent::Frame(_, frame)) => {
                let hit = frame_text(&frame).contains(needle);
                out.push(frame);
                if hit {
                    return out;
                }
            }
            Ok(_) => {}
            Err(TryRecvError::Empty) => tokio::time::sleep(Duration::from_millis(10)).await,
            Err(other) => panic!("receiver error: {other:?}"),
        }
    }
}

/// Test 1: `printf hi; printf there` yields frames with both words, then state `Exited` with exit code 0.
#[tokio::test]
async fn t1_output_is_framed_and_exit_is_reported() {
    if !can_run() {
        return;
    }
    let mgr = TerminalManager::new(ManagerConfig::default());
    let s = sid("s1");
    let info = mgr.create(request(&s, &root("t1"), &["-c", "printf hi; printf there"])).unwrap();
    let code = wait_exited(&mgr, &s, &info.id, Duration::from_secs(2)).await;
    let text = screen_text(&mgr, &s, &info.id);
    assert!(text.contains("hi") && text.contains("there"), "frames: {text:?}");
    assert_eq!(code, Some(0));
    mgr.close(&s, &info.id).await.unwrap();
}

/// Test 2: `echo $((2+3))` typed into `/bin/sh` shows `5` in a frame.
#[tokio::test]
async fn t2_written_input_reaches_the_shell() {
    if !can_run() {
        return;
    }
    let mgr = TerminalManager::new(ManagerConfig::default());
    let s = sid("s1");
    let info = mgr.create(request(&s, &root("t2"), &[])).unwrap();
    mgr.write(&s, &info.id, b"echo $((2+3))\nexit\n").await.unwrap();
    wait_exited(&mgr, &s, &info.id, Duration::from_secs(5)).await;
    let text = screen_text(&mgr, &s, &info.id);
    assert!(text.contains('5'), "frames: {text:?}");
    mgr.close(&s, &info.id).await.unwrap();
}

/// Test 3: a resize to 100x30 before `stty size` makes the shell report `30 100`.
#[tokio::test]
async fn t3_resize_is_visible_to_the_shell() {
    if !can_run() {
        return;
    }
    let mgr = TerminalManager::new(ManagerConfig::default());
    let s = sid("s1");
    let info = mgr.create(request(&s, &root("t3"), &[])).unwrap();
    mgr.resize(&s, &info.id, TermSize { cols: 100, rows: 30 }).await.unwrap();
    mgr.write(&s, &info.id, b"stty size\nexit\n").await.unwrap();
    wait_exited(&mgr, &s, &info.id, Duration::from_secs(5)).await;
    let text = screen_text(&mgr, &s, &info.id);
    assert!(text.contains("30 100"), "frames: {text:?}");
    assert_eq!(mgr.info(&s, &info.id).unwrap().cols, 100);
    mgr.close(&s, &info.id).await.unwrap();
}

/// Test 4: two subscribers receive the same frames in the same order, including the frame with `one`.
#[tokio::test]
async fn t4_two_subscribers_get_the_same_frames_in_order() {
    if !can_run() {
        return;
    }
    let mgr = TerminalManager::new(ManagerConfig::default());
    let s = sid("s1");
    let info = mgr.create(request(&s, &root("t4"), &["-c", "read _; printf one"])).unwrap();
    let mut a = mgr.attach(&s, &info.id, ClientId(1)).unwrap();
    let mut b = mgr.attach(&s, &info.id, ClientId(2)).unwrap();
    mgr.write(&s, &info.id, b"\n").await.unwrap();
    let fa = frames_until(&mut a, "one").await;
    let fb = frames_until(&mut b, "one").await;
    assert_eq!(fa, fb);
    assert!(fa.windows(2).all(|w| w[0].seq < w[1].seq), "seq not increasing: {fa:?}");
    mgr.close(&s, &info.id).await.unwrap();
}

/// Test 5: a terminal of session 2 is `NotFound` for session 1, and each session lists only its own terminal.
#[tokio::test]
async fn t5_other_session_gets_not_found() {
    if !can_run() {
        return;
    }
    let mgr = TerminalManager::new(ManagerConfig::default());
    let (s1, s2) = (sid("s1"), sid("s2"));
    let r = root("t5");
    let t1 = mgr.create(request(&s1, &r, &["-c", "sleep 30"])).unwrap();
    let t2 = mgr.create(request(&s2, &r, &["-c", "sleep 30"])).unwrap();
    assert!(matches!(mgr.snapshot(&s1, &t2.id).await, Err(TermError::NotFound)));
    assert!(matches!(mgr.info(&s1, &t2.id), Err(TermError::NotFound)));
    assert!(mgr.snapshot(&s1, &t1.id).await.is_ok());
    let listed1: Vec<TerminalId> = mgr.list(&s1).into_iter().map(|i| i.id).collect();
    let listed2: Vec<TerminalId> = mgr.list(&s2).into_iter().map(|i| i.id).collect();
    assert_eq!(listed1, vec![t1.id.clone()]);
    assert_eq!(listed2, vec![t2.id.clone()]);
    mgr.close(&s1, &t1.id).await.unwrap();
    mgr.close(&s2, &t2.id).await.unwrap();
}
/// Test 6: after 400 frames the ring holds the newest 256; `frames_since(1)` is `None`, and the last 5 are consecutive.
#[tokio::test]
async fn t6_ring_keeps_newest_frames_and_reports_evicted_seq() {
    if !can_run() {
        return;
    }
    let mgr = TerminalManager::new(ManagerConfig::default());
    let s = sid("s1");
    let script = "i=0; while [ $i -lt 400 ]; do printf x; sleep 0; i=$((i+1)); done";
    let info = mgr.create(request(&s, &root("t6"), &["-c", script])).unwrap();
    wait_exited(&mgr, &s, &info.id, Duration::from_secs(20)).await;
    let snap = mgr.snapshot(&s, &info.id).await.unwrap();
    let last = snap.seq;
    assert!(last >= 300, "only {last} frames were produced");
    assert!(mgr.frames_since(&s, &info.id, 1).unwrap().is_none());
    assert!(mgr.frames_since(&s, &info.id, last - 257).unwrap().is_none());
    let exact = mgr.frames_since(&s, &info.id, last - 256).unwrap().expect("256 frames in ring");
    assert_eq!(exact.len(), 256);
    let tail = mgr.frames_since(&s, &info.id, last - 5).unwrap().expect("last 5 in ring");
    let seqs: Vec<u64> = tail.iter().map(|f| f.seq).collect();
    assert_eq!(seqs, (last - 4..=last).collect::<Vec<u64>>());
    mgr.close(&s, &info.id).await.unwrap();
}

/// Test for the close path: `close` stops the child and returns only after it is reaped.
#[tokio::test]
async fn close_stops_the_child() {
    if !can_run() {
        return;
    }
    let mgr = TerminalManager::new(ManagerConfig::default());
    let s = sid("s1");
    let r = root("close");
    let (info, pid) = spawn_sleeper(&mgr, &s, &r, "close").await;
    mgr.close(&s, &info.id).await.unwrap();
    assert!(is_gone(pid), "child {pid} still alive after close");
    assert!(matches!(mgr.info(&s, &info.id), Err(TermError::NotFound)));
}

/// Dropping the manager (without `close`) stops every child: the actors see their command channel closed.
#[tokio::test]
async fn dropping_the_manager_stops_the_child() {
    if !can_run() {
        return;
    }
    let mgr = TerminalManager::new(ManagerConfig::default());
    let s = sid("s1");
    let (_info, pid) = spawn_sleeper(&mgr, &s, &root("drop"), "drop").await;
    drop(mgr);
    wait_for(Duration::from_secs(3), "child gone after manager drop", || is_gone(pid)).await;
}

/// A subscriber that never reads does not stop the actor: the child still exits, and the receiver sees `Lagged`.
#[tokio::test]
async fn slow_subscriber_does_not_block_the_actor() {
    if !can_run() {
        return;
    }
    let mgr = TerminalManager::new(ManagerConfig::default());
    let s = sid("s1");
    let info = mgr.create(request(&s, &root("slow"), &["-c", "yes abcdefghij | head -c 8000000"])).unwrap();
    let mut rx = mgr.attach(&s, &info.id, ClientId(1)).unwrap();
    let code = wait_exited(&mgr, &s, &info.id, Duration::from_secs(20)).await;
    assert_eq!(code, Some(0));
    let mut lagged = false;
    loop {
        match rx.try_recv() {
            Err(TryRecvError::Lagged(_)) => lagged = true,
            Err(_) => break,
            Ok(_) => {}
        }
    }
    assert!(lagged, "the receiver never reported Lagged");
    mgr.close(&s, &info.id).await.unwrap();
}

/// Extraction returns the plain text of the selected cells, without ANSI sequences.
#[tokio::test]
async fn extract_returns_plain_text_of_the_range() {
    if !can_run() {
        return;
    }
    let mgr = TerminalManager::new(ManagerConfig::default());
    let s = sid("s1");
    let info = mgr.create(request(&s, &root("extract"), &["-c", "printf 'hello world'; sleep 30"])).unwrap();
    wait_for(Duration::from_secs(5), "text on screen", || screen_text(&mgr, &s, &info.id).contains("hello"))
        .await;
    let from = GridPoint { row: 0, col: 0 };
    let to = GridPoint { row: 0, col: 5 };
    let text = mgr.extract_text(&s, &info.id, from, to).await.unwrap();
    assert_eq!(text, "hello");
    mgr.close(&s, &info.id).await.unwrap();
}

/// Limits: a session may hold 2, the server 3. The third in one session and the fourth on the server are refused.
#[tokio::test]
async fn per_session_and_total_limits_are_enforced() {
    if !can_run() {
        return;
    }
    let cfg = ManagerConfig { max_per_session: 2, max_total: 3, ..ManagerConfig::default() };
    let mgr = TerminalManager::new(cfg);
    let (s1, s2) = (sid("s1"), sid("s2"));
    let r = root("limits");
    let a = mgr.create(request(&s1, &r, &["-c", "sleep 30"])).unwrap();
    let b = mgr.create(request(&s1, &r, &["-c", "sleep 30"])).unwrap();
    assert!(matches!(
        mgr.create(request(&s1, &r, &["-c", "sleep 30"])),
        Err(TermError::Limit("per session"))
    ));
    let c = mgr.create(request(&s2, &r, &["-c", "sleep 30"])).unwrap();
    assert!(matches!(mgr.create(request(&s2, &r, &["-c", "sleep 30"])), Err(TermError::Limit("total"))));
    for (session, info) in [(&s1, &a), (&s1, &b), (&s2, &c)] {
        mgr.close(session, &info.id).await.unwrap();
    }
}

/// Starts `sleep 30` in a shell that first writes its pid to a file under `root`, and returns the pid.
async fn spawn_sleeper(mgr: &TerminalManager, s: &SessionId, root: &Path, name: &str) -> (TerminalInfo, u32) {
    let pidfile = root.join(format!("{name}.pid"));
    let _ = std::fs::remove_file(&pidfile);
    let script = format!("printf %s $$ > '{}'; sleep 30", pidfile.display());
    let info = mgr.create(request(s, root, &["-c", &script])).unwrap();
    let mut pid = 0_u32;
    wait_for(Duration::from_secs(5), "pid file", || {
        match std::fs::read_to_string(&pidfile).ok().and_then(|t| t.trim().parse::<u32>().ok()) {
            Some(value) => {
                pid = value;
                true
            }
            None => false,
        }
    })
    .await;
    (info, pid)
}

/// True when `pid` is a zombie or has no `/proc` entry.
fn is_gone(pid: u32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat.rsplit(')').next().and_then(|rest| rest.trim_start().chars().next()) == Some('Z'),
        Err(_) => true,
    }
}

/// A child that ignores `SIGHUP` survives the first signal, so only the `SIGKILL` step of teardown ends it.
#[tokio::test]
async fn close_kills_a_child_that_ignores_hup() {
    if !can_run() {
        return;
    }
    let mgr = TerminalManager::new(ManagerConfig::default());
    let s = sid("s1");
    let r = root("hup");
    let pidfile = r.join("hup.pid");
    let _ = std::fs::remove_file(&pidfile);
    let script = format!("trap '' HUP; printf %s $$ > '{}'; sleep 30", pidfile.display());
    let info = mgr.create(request(&s, &r, &["-c", &script])).unwrap();
    let mut pid = 0_u32;
    wait_for(Duration::from_secs(5), "pid file", || {
        match std::fs::read_to_string(&pidfile).ok().and_then(|t| t.trim().parse::<u32>().ok()) {
            Some(value) => {
                pid = value;
                true
            }
            None => false,
        }
    })
    .await;
    let started = Instant::now();
    mgr.close(&s, &info.id).await.unwrap();
    // Real teardown: HUP grace (0.5 s) then SIGKILL and an immediate reap. Without the SIGKILL step the actor waits
    // the full KILL_WAIT (1 s) before the drop kills the child, so the bound separates the two.
    assert!(started.elapsed() < Duration::from_millis(1250), "close took {:?}", started.elapsed());
    assert!(is_gone(pid), "child {pid} ignoring HUP still alive after close");
}
