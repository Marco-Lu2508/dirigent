//! Acceptance tests of ED8: the path index, its skip rules, symlink handling, binary flag, notify invalidation and
//! the atomic swap. Fixtures are synthetic, written by hand into a temporary directory under `TMPDIR`.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use dirigent_files::WorkspaceRoot;
use dirigent_search::index::{IndexHandle, build_blocking};
use dirigent_types::WorkspacePath;
use tempfile::TempDir;

/// A temporary directory holding `root/` (the workspace) and a sibling `outside/` that is not part of it.
fn fixture() -> (TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("root");
    fs::create_dir_all(&root).unwrap();
    (tmp, root)
}

fn write(root: &Path, rel: &str, bytes: &[u8]) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn register(root: &Path) -> WorkspaceRoot {
    WorkspaceRoot::register(root).unwrap()
}

fn paths(index: &dirigent_search::index::PathIndex) -> Vec<String> {
    index.entries().iter().map(|e| e.path.to_string()).collect()
}

/// Polls `check` until it holds or `deadline` passes.
fn wait_for(deadline: Duration, check: impl Fn() -> bool) -> bool {
    let start = Instant::now();
    loop {
        if check() {
            return true;
        }
        if start.elapsed() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Root with `a.txt`, `src/lib.rs`, `.gitignore` (`target/`), `target/x.o`, `.env` and `.git/config`.
fn standard_fixture() -> (TempDir, PathBuf) {
    let (tmp, root) = fixture();
    write(&root, "a.txt", b"a\n");
    write(&root, "src/lib.rs", b"fn main() {}\n");
    write(&root, ".gitignore", b"target/\n");
    write(&root, "target/x.o", b"obj\n");
    write(&root, ".env", b"KEY=value\n");
    write(&root, ".git/config", b"[core]\n");
    (tmp, root)
}

/// Test 1: `.gitignore` and `.env` are hidden, `target/x.o` is gitignored, `.git/config` is skipped.
#[tokio::test(flavor = "multi_thread")]
async fn test1_standard_skip_rules() {
    let (_tmp, root) = standard_fixture();
    let ws = register(&root);
    assert_eq!(paths(&build_blocking(&ws)), vec!["a.txt", "src/lib.rs"]);

    let handle = IndexHandle::open(ws);
    assert!(handle.rebuild(), "no build started");
    assert!(wait_for(Duration::from_secs(3), || !handle.status().building));
    assert_eq!(handle.status().files, 2);
    assert!(handle.ignored(&WorkspacePath::new("target/x.o").unwrap()));
    assert!(handle.ignored(&WorkspacePath::new(".git/config").unwrap()));
    assert!(!handle.ignored(&WorkspacePath::new("a.txt").unwrap()));
}

/// Test 2: `src/lib.rs` has basename offset 4.
#[test]
fn test2_basename_offset() {
    let (_tmp, root) = standard_fixture();
    let index = build_blocking(&register(&root));
    let lib = index.entries().iter().find(|e| &*e.path == "src/lib.rs").unwrap();
    assert_eq!(lib.basename, 4);
    assert_eq!(lib.name(), "lib.rs");
    let top = index.entries().iter().find(|e| &*e.path == "a.txt").unwrap();
    assert_eq!(top.basename, 0);
}

/// Test 3: a symlink to a directory outside the root is not indexed and the walk does not descend into it.
#[cfg(unix)]
#[test]
fn test3_symlink_to_outside_directory_is_not_followed() {
    let (tmp, root) = fixture();
    write(&root, "a.txt", b"a\n");
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.txt"), b"outside\n").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();

    let index = build_blocking(&register(&root));
    assert_eq!(paths(&index), vec!["a.txt"]);
    assert!(index.entries().iter().all(|e| !e.path.starts_with("link")));
    assert!(index.entries().iter().all(|e| !e.path.contains("secret")));
}

/// Test 4: `img.png` holding text bytes is indexed with the binary flag and not yielded by `iter_text`.
#[test]
fn test4_binary_extension_is_flagged_and_skipped_by_text_iterator() {
    let (_tmp, root) = fixture();
    write(&root, "img.png", b"not really a png\n");
    write(&root, "notes.txt", b"text\n");
    let index = build_blocking(&register(&root));

    let png = index.entries().iter().find(|e| &*e.path == "img.png").unwrap();
    assert!(png.binary);
    let text: Vec<&str> = index.iter_text().map(|e| &*e.path).collect();
    assert_eq!(text, vec!["notes.txt"]);
}

/// Test 5: after `build`, a new file in the root makes `status().files` grow by one within 3 s.
#[tokio::test(flavor = "multi_thread")]
async fn test5_watch_invalidates_the_index() {
    let (_tmp, root) = standard_fixture();
    let handle = IndexHandle::open(register(&root));
    let built = dirigent_search::build(handle.root()).await.unwrap();
    assert_eq!(built.len(), 2);
    assert!(handle.rebuild(), "no build started");
    assert!(wait_for(Duration::from_secs(3), || !handle.status().building));
    let before = handle.status().files;
    handle.watch().unwrap();

    write(&root, "new.txt", b"new\n");
    let grew = wait_for(Duration::from_secs(3), || handle.status().files == before + 1);
    assert!(grew, "index did not grow within 3 s: {:?}", handle.status());
}

/// Test 6: a reader holding the old snapshot sees the old count while a rebuild waits before its swap.
#[cfg(feature = "testkit")]
#[tokio::test(flavor = "multi_thread")]
async fn test6_swap_is_atomic() {
    let (_tmp, root) = standard_fixture();
    let handle = IndexHandle::open(register(&root));
    assert!(handle.rebuild(), "no build started");
    assert!(wait_for(Duration::from_secs(3), || !handle.status().building));
    let old = handle.snapshot();
    let old_count = old.len();

    for i in 0..5 {
        write(&root, &format!("extra{i}.txt"), b"x\n");
    }
    let gate = Arc::new(Barrier::new(2));
    handle.set_build_gate(Arc::clone(&gate));
    assert!(handle.rebuild());
    assert!(wait_for(Duration::from_secs(3), || handle.status().building));

    // The build has walked the new files and is parked before its swap.
    assert_eq!(handle.snapshot().len(), old_count);
    assert_eq!(old.len(), old_count);
    gate.wait();
    assert!(wait_for(Duration::from_secs(3), || !handle.status().building));
    assert_eq!(handle.snapshot().len(), old_count + 5);
    assert_eq!(old.len(), old_count, "a held snapshot must not change");
}

/// Test 7 (scaled): a 5,000-file tree builds well inside the 30 s budget. The 100,000-file run is the ignored test
/// below and is not part of the default run.
#[test]
fn test7_build_smoke_5000_files() {
    let (_tmp, root) = fixture();
    populate(&root, 5, 1_000);
    let ws = register(&root);
    let start = Instant::now();
    let index = build_blocking(&ws);
    let elapsed = start.elapsed();
    assert_eq!(index.len(), 5_000);
    assert!(elapsed < Duration::from_secs(30), "5,000-file build took {elapsed:?}");
}

/// The 100,000-file budget run (ED-B3/ED-B4 input). Not part of the default run: `cargo test -- --ignored`.
#[test]
#[ignore = "100,000-file tree; run on demand"]
fn test7_build_budget_100000_files() {
    let (_tmp, root) = fixture();
    populate(&root, 100, 1_000);
    let ws = register(&root);
    let start = Instant::now();
    let index = build_blocking(&ws);
    let elapsed = start.elapsed();
    assert_eq!(index.len(), 100_000);
    assert!(elapsed < Duration::from_secs(30), "100,000-file build took {elapsed:?}");
}

/// Creates `dirs` directories of `per_dir` empty files each, under `root/d<n>/`.
fn populate(root: &Path, dirs: usize, per_dir: usize) {
    for d in 0..dirs {
        let dir = root.join(format!("d{d}"));
        fs::create_dir_all(&dir).unwrap();
        for f in 0..per_dir {
            fs::write(dir.join(format!("f{f}.txt")), b"").unwrap();
        }
    }
}
