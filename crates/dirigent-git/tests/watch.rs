//! Acceptance tests 1 to 5 of GIT16: the change watcher, checked against the git CLI.
//!
//! Waits poll with a deadline instead of sleeping for a fixed time; sleeps appear only where a test
//! must show that nothing happens.

#![allow(clippy::unwrap_used, clippy::expect_used)]
// Fixture setup commands return their output; setup steps do not need it.
#![allow(unused_must_use)]

use std::path::Path;
use std::process::{Command, ExitStatus};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dirigent_git::GitError;
use dirigent_git::testkit::FixtureRepo;
use dirigent_git::watch::{GitChange, GitWatcher};

/// Every callback received, in order.
type Log = Arc<Mutex<Vec<GitChange>>>;

/// A callback that appends to a shared log, and the log itself.
fn recorder() -> (Log, impl Fn(GitChange) + Send + 'static) {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&log);
    (log, move |change| sink.lock().unwrap().push(change))
}

/// Number of callbacks received so far.
fn count(log: &Log) -> usize {
    log.lock().unwrap().len()
}

/// The union of the flags of every callback from index `from` on.
fn union_since(log: &Log, from: usize) -> GitChange {
    let calls = log.lock().unwrap();
    calls[from..].iter().fold(GitChange::default(), |acc, c| GitChange {
        head: acc.head || c.head,
        index: acc.index || c.index,
        refs: acc.refs || c.refs,
        operation: acc.operation || c.operation,
    })
}

/// Polls until `done` holds for the union of the callbacks from `from` on, or the deadline passes.
fn wait_union(log: &Log, from: usize, deadline: Duration, done: impl Fn(GitChange) -> bool) -> bool {
    let start = Instant::now();
    loop {
        if done(union_since(log, from)) {
            return true;
        }
        if start.elapsed() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Runs `git <args>` in `dir` with the kit's fixed identity and returns its exit status, whatever it is.
fn git_status(dir: &Path, args: &[&str]) -> ExitStatus {
    Command::new("git")
        .current_dir(dir)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "T")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "T")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .status()
        .unwrap()
}

/// A repository on `main` with one commit containing `a.txt`.
fn repo_with_commit() -> FixtureRepo {
    let repo = FixtureRepo::new();
    repo.write_bytes("a.txt", b"one\n");
    repo.git(&["add", "a.txt"]);
    repo.git(&["commit", "-q", "-m", "init"]);
    repo
}

/// A repository on `main` where `side` and `main` changed the same line of `c.txt`, so merging
/// `side` into `main` conflicts.
fn repo_with_conflict() -> FixtureRepo {
    let repo = FixtureRepo::new();
    repo.write_bytes("c.txt", b"base\n");
    repo.git(&["add", "c.txt"]);
    repo.git(&["commit", "-q", "-m", "base"]);
    repo.git(&["branch", "side"]);
    repo.write_bytes("c.txt", b"main\n");
    repo.git(&["commit", "-q", "-a", "-m", "main change"]);
    repo.git(&["checkout", "-q", "side"]);
    repo.write_bytes("c.txt", b"side\n");
    repo.git(&["commit", "-q", "-a", "-m", "side change"]);
    repo.git(&["checkout", "-q", "main"]);
    repo
}

/// Test 1: a commit calls back with head or refs and index set; ten rapid adds make at most three callbacks.
#[test]
fn commit_calls_back_with_head_or_refs_and_index() {
    let repo = repo_with_commit();
    let (log, on_change) = recorder();
    let _watcher = GitWatcher::start(repo.root(), on_change).unwrap();

    repo.write_bytes("b.txt", b"two\n");
    repo.git(&["add", "b.txt"]);
    repo.git(&["commit", "-q", "-m", "two"]);

    let ok = wait_union(&log, 0, Duration::from_secs(2), |c| (c.head || c.refs) && c.index);
    assert!(ok, "no callback with head/refs and index: {:?}", log.lock().unwrap());
}

#[test]
fn ten_rapid_adds_make_at_most_three_callbacks() {
    let repo = repo_with_commit();
    for i in 0..10 {
        repo.write_bytes(&format!("f{i}.txt"), b"x\n");
    }
    let (log, on_change) = recorder();
    let _watcher = GitWatcher::start(repo.root(), on_change).unwrap();

    for i in 0..10 {
        let name = format!("f{i}.txt");
        repo.git(&["add", name.as_str()]);
    }
    // Wait until the burst has been quiet for three debounce windows before counting.
    let quiet = Instant::now();
    while quiet.elapsed() < Duration::from_millis(900) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let calls = count(&log);
    assert!((1..=3).contains(&calls), "expected 1 to 3 callbacks, got {calls}: {:?}", log.lock().unwrap());
}

/// Test 2: `git branch` sets refs; a conflicting merge sets operation and index; `merge --abort` sets operation.
#[test]
fn branch_and_merge_set_their_flags() {
    let repo = repo_with_conflict();
    let (log, on_change) = recorder();
    let _watcher = GitWatcher::start(repo.root(), on_change).unwrap();

    repo.git(&["branch", "x"]);
    assert!(wait_union(&log, 0, Duration::from_secs(2), |c| c.refs), "branch gave no refs callback");

    let from = count(&log);
    let merged = git_status(repo.root(), &["merge", "side"]);
    assert!(!merged.success(), "merge was expected to conflict");
    let ok = wait_union(&log, from, Duration::from_secs(2), |c| c.operation && c.index);
    assert!(ok, "conflicting merge gave no operation+index callback: {:?}", log.lock().unwrap());

    let from = count(&log);
    assert!(git_status(repo.root(), &["merge", "--abort"]).success());
    let ok = wait_union(&log, from, Duration::from_secs(2), |c| c.operation);
    assert!(ok, "merge --abort gave no operation callback: {:?}", log.lock().unwrap());
}

/// Test 3: a work-tree file and a lock file produce no callback within 1.5 s.
#[test]
fn work_tree_file_and_index_lock_do_not_call_back() {
    let repo = repo_with_commit();
    // Created before the watcher starts, so the watch covers files written into it at once.
    std::fs::create_dir_all(repo.root().join("docs")).unwrap();
    let (log, on_change) = recorder();
    let _watcher = GitWatcher::start(repo.root(), on_change).unwrap();

    repo.write_bytes("plain.txt", b"edit\n");
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(count(&log), 0, "work-tree file gave a callback: {:?}", log.lock().unwrap());

    std::fs::write(repo.root().join(".git").join("index.lock"), b"").unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(count(&log), 0, "index.lock gave a callback: {:?}", log.lock().unwrap());

    // Work-tree files whose names are git state names must not call back either: a recursive watch
    // of the work tree would classify them as HEAD and index.
    std::fs::write(repo.root().join("docs").join("HEAD"), b"x\n").unwrap();
    std::fs::write(repo.root().join("docs").join("index"), b"x\n").unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(count(&log), 0, "work-tree file named like state gave a callback: {:?}", log.lock().unwrap());
}

/// Test 6 (added for M5): in a linked worktree, deleting a packed-only ref rewrites `packed-refs`
/// in the common directory and creates no loose file under `refs/`, so only the common-directory
/// watch can see it; it must call back with refs set.
#[test]
fn packed_ref_change_in_linked_worktree_calls_back() {
    let repo = repo_with_commit();
    repo.git(&["branch", "x"]);
    assert!(git_status(repo.root(), &["pack-refs", "--all"]).success());
    let worktree = repo.linked_worktree("feature");
    let (log, on_change) = recorder();
    let _watcher = GitWatcher::start(&worktree, on_change).unwrap();

    assert!(git_status(&worktree, &["update-ref", "-d", "refs/heads/x"]).success());
    let ok = wait_union(&log, 0, Duration::from_secs(2), |c| c.refs);
    assert!(ok, "packed-refs rewrite gave no refs callback: {:?}", log.lock().unwrap());
}

/// Test 4: after the watcher is dropped, a commit produces no callback for 1 s.
#[test]
fn dropped_watcher_is_silent() {
    let repo = repo_with_commit();
    let (log, on_change) = recorder();
    let watcher = GitWatcher::start(repo.root(), on_change).unwrap();
    drop(watcher);
    let before = count(&log);

    repo.write_bytes("b.txt", b"two\n");
    repo.git(&["add", "b.txt"]);
    repo.git(&["commit", "-q", "-m", "two"]);
    std::thread::sleep(Duration::from_millis(1000));
    assert_eq!(count(&log), before, "callback after drop");
}

/// Test 5: a commit inside a linked worktree calls back.
#[test]
fn linked_worktree_commit_calls_back() {
    let repo = repo_with_commit();
    let worktree = repo.linked_worktree("feature");
    let (log, on_change) = recorder();
    let _watcher = GitWatcher::start(&worktree, on_change).unwrap();

    std::fs::write(worktree.join("b.txt"), b"two\n").unwrap();
    assert!(git_status(&worktree, &["add", "b.txt"]).success());
    assert!(git_status(&worktree, &["commit", "-q", "-m", "two"]).success());

    let ok = wait_union(&log, 0, Duration::from_secs(2), |c| (c.head || c.refs) && c.index);
    assert!(ok, "linked worktree commit gave no callback: {:?}", log.lock().unwrap());
}

/// A directory that is not a repository is rejected with `NotARepo`.
#[test]
fn non_repository_is_rejected() {
    let dir = tempfile::TempDir::new().unwrap();
    let result = GitWatcher::start(dir.path(), |_| {});
    assert!(matches!(result, Err(GitError::NotARepo)));
}
