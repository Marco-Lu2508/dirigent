//! Acceptance tests of GIT8: stage, unstage, hunk staging, discard and ignore.
//! Every expected state is read back through the git CLI (the oracle), never through the code under test.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dirigent_diff::build::{DiffOptions, diff_texts};
use dirigent_git::repo::Repo;
use dirigent_git::testkit::FixtureRepo;
use dirigent_git::{GitConfig, GitError, GitRunner};
use tempfile::TempDir;

/// A runner whose git home is a fresh temporary directory that outlives the test.
fn live_runner() -> Arc<GitRunner> {
    let home = TempDir::new().unwrap().keep().join("home");
    GitRunner::new(GitConfig { home, ..GitConfig::default() })
}

async fn open(fx: &FixtureRepo) -> Repo {
    Repo::open(&live_runner(), fx.root()).await.unwrap()
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

/// Porcelain v2 status, the comparison key of the twin tests.
fn status(fx: &FixtureRepo) -> String {
    fx.git(&["status", "--porcelain=v2"])
}

/// Every file of the work tree (not `.git`) with its bytes, for "nothing changed" checks.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.file_name().is_some_and(|n| n == ".git") {
                continue;
            }
            if path.is_dir() {
                stack.push(path);
            } else {
                let rel = path.strip_prefix(root).unwrap().to_path_buf();
                out.insert(rel, std::fs::read(&path).unwrap());
            }
        }
    }
    out
}

/// Thirty lines `l1`..`l30`, with the given 1-based lines replaced.
fn numbered(changes: &[(usize, &str)]) -> String {
    let mut lines: Vec<String> = (1..=30).map(|i| format!("l{i}")).collect();
    for (at, text) in changes {
        lines[at - 1] = (*text).to_string();
    }
    lines.join("\n") + "\n"
}

#[tokio::test]
async fn stage_all_matches_add_all_and_unstage_restores() {
    let fx = FixtureRepo::new();
    for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
        fx.write_bytes(name, b"base\n");
    }
    let _ = fx.git(&["add", "-A"]);
    let _ = fx.git(&["commit", "-q", "-m", "base"]);
    fx.write_bytes("a.txt", b"changed\n");
    fx.write_bytes("n.txt", b"new\n");
    let _ = fx.git(&["rm", "-q", "c.txt"]);
    std::fs::remove_file(fx.root().join("d.txt")).unwrap();
    fx.write_bytes("r.txt", b"base\n");
    let before = status(&fx);

    let twin = fx.twin();
    let repo = open(&fx).await;
    // c.txt is a staged deletion: it is in the list and must be skipped without failing the call.
    repo.stage(&strings(&["a.txt", "n.txt", "c.txt", "d.txt", "r.txt"])).await.unwrap();
    let _ = twin.git(&["add", "-A"]);
    assert_eq!(status(&fx), status(&twin));
    assert!(status(&fx).contains('R'), "rename of d.txt to r.txt is expected in the index");

    repo.unstage(&strings(&["a.txt", "n.txt", "d.txt", "r.txt"])).await.unwrap();
    assert_eq!(status(&fx), before);
}

#[tokio::test]
async fn unstage_on_unborn_branch_makes_file_untracked_again() {
    let fx = FixtureRepo::new();
    fx.write_bytes("x.txt", b"x\n");
    let repo = open(&fx).await;
    repo.stage(&strings(&["x.txt"])).await.unwrap();
    assert!(status(&fx).contains("1 A. "), "x.txt should be added: {}", status(&fx));
    repo.unstage(&strings(&["x.txt"])).await.unwrap();
    assert!(status(&fx).contains("? x.txt"), "x.txt should be untracked: {}", status(&fx));
}

#[tokio::test]
async fn hunk_staging_round_trips_and_discards_one_hunk() {
    let fx = FixtureRepo::new();
    let base = numbered(&[]);
    let changed = numbered(&[(2, "X2"), (15, "X15"), (28, "X28")]);
    fx.write_bytes("f.txt", base.as_bytes());
    let _ = fx.git(&["add", "-A"]);
    let _ = fx.git(&["commit", "-q", "-m", "base"]);
    fx.write_bytes("f.txt", changed.as_bytes());
    let file = diff_texts(&base, &changed, "f.txt", "f.txt", &DiffOptions::default());
    assert_eq!(file.hunks.len(), 3);
    let repo = open(&fx).await;

    // Stage hunk 1 only: the index holds that change, the work tree still differs by the other two.
    repo.stage_hunks(&file, &[1], false).await.unwrap();
    assert_eq!(fx.git(&["show", ":f.txt"]), numbered(&[(15, "X15")]));
    assert_eq!(fx.git(&["diff", "--cached", "--numstat"]), "1\t1\tf.txt\n");
    assert_eq!(fx.git(&["diff", "--numstat"]), "2\t2\tf.txt\n");

    // Unstage the same hunk: the index returns to HEAD.
    repo.stage_hunks(&file, &[1], true).await.unwrap();
    assert_eq!(fx.git(&["show", ":f.txt"]), base);
    assert_eq!(fx.git(&["diff", "--numstat"]), "3\t3\tf.txt\n");

    // Discard hunk 0 in the work tree: line 2 comes back, the other two changes stay.
    repo.discard_hunks(&file, &[0]).await.unwrap();
    let after = std::fs::read_to_string(fx.root().join("f.txt")).unwrap();
    assert_eq!(after, numbered(&[(15, "X15"), (28, "X28")]));
    assert_eq!(fx.git(&["diff", "--numstat"]), "2\t2\tf.txt\n");
}

#[tokio::test]
async fn hunk_out_of_range_is_invalid_input() {
    let fx = FixtureRepo::new();
    let base = numbered(&[]);
    let changed = numbered(&[(2, "X2")]);
    fx.write_bytes("f.txt", base.as_bytes());
    let _ = fx.git(&["add", "-A"]);
    let _ = fx.git(&["commit", "-q", "-m", "base"]);
    fx.write_bytes("f.txt", changed.as_bytes());
    let file = diff_texts(&base, &changed, "f.txt", "f.txt", &DiffOptions::default());
    let repo = open(&fx).await;
    let err = repo.stage_hunks(&file, &[7], false).await.unwrap_err();
    assert!(matches!(err, GitError::InvalidInput(_)), "got {err:?}");
    assert_eq!(fx.git(&["diff", "--cached", "--name-only"]), "");
}

#[tokio::test]
async fn discard_preview_changes_nothing_and_discard_follows_the_rules() {
    let fx = FixtureRepo::new();
    for name in ["a.txt", "b.txt", "k.txt", "t.txt"] {
        fx.write_bytes(name, b"base\n");
    }
    let _ = fx.git(&["add", "-A"]);
    let _ = fx.git(&["commit", "-q", "-m", "base"]);
    fx.write_bytes("a.txt", b"a2\n"); // unstaged change
    fx.write_bytes("b.txt", b"b2\n");
    let _ = fx.git(&["add", "b.txt"]); // staged change
    fx.write_bytes("e.txt", b"e\n");
    let _ = fx.git(&["add", "e.txt"]); // added, not in HEAD
    fx.write_bytes("u.txt", b"u\n"); // untracked
    let paths = strings(&["a.txt", "b.txt", "k.txt", "e.txt", "u.txt"]);
    let repo = open(&fx).await;

    let before_files = snapshot(fx.root());
    let before_status = status(&fx);
    let preview = repo.discard_preview(&paths, true).await.unwrap();
    assert_eq!(snapshot(fx.root()), before_files, "preview modified a file");
    assert_eq!(status(&fx), before_status, "preview changed the index");
    let mut files = preview.files.clone();
    files.sort();
    assert_eq!(files, strings(&["a.txt", "b.txt", "e.txt"]));
    assert_eq!(preview.untracked, strings(&["u.txt"]));
    assert_eq!(repo.discard_preview(&paths, false).await.unwrap().untracked, Vec::<String>::new());

    // Without include_untracked: u.txt is left alone, the tracked and added-only paths are reverted.
    repo.discard(&paths, false).await.unwrap();
    assert_eq!(std::fs::read_to_string(fx.root().join("a.txt")).unwrap(), "base\n");
    assert_eq!(std::fs::read_to_string(fx.root().join("b.txt")).unwrap(), "base\n");
    assert!(!fx.root().join("e.txt").exists(), "added-only file must be deleted");
    assert!(fx.root().join("u.txt").exists());
    assert_eq!(fx.git(&["diff", "--cached", "--name-only"]), "");

    // With include_untracked: the untracked file goes; the clean tracked k.txt and t.txt are not cleaned.
    // t.txt is unmodified and sits in the same list; both keep their bytes, their HEAD entry and their tracking.
    let head_before = fx.git(&["rev-parse", "HEAD"]);
    fx.write_bytes("u.txt", b"u\n"); // recreated: the discard above removed it
    repo.discard(&strings(&["k.txt", "t.txt", "u.txt"]), true).await.unwrap();
    assert!(!fx.root().join("u.txt").exists());
    assert_eq!(std::fs::read_to_string(fx.root().join("k.txt")).unwrap(), "base\n");
    assert_eq!(std::fs::read_to_string(fx.root().join("t.txt")).unwrap(), "base\n");
    assert_eq!(
        fx.git(&["ls-files", "--", "k.txt", "t.txt"]),
        "k.txt\nt.txt\n",
        "tracked paths must stay tracked"
    );
    assert_eq!(fx.git(&["rev-parse", "HEAD"]), head_before);
    assert_eq!(
        fx.git(&["status", "--porcelain"]),
        "",
        "clean tracked paths must not appear as changed or untracked"
    );
}

#[tokio::test]
async fn option_and_glob_like_names_are_handled_one_by_one() {
    let fx = FixtureRepo::new();
    fx.write_bytes("base.txt", b"base\n");
    let _ = fx.git(&["add", "-A"]);
    let _ = fx.git(&["commit", "-q", "-m", "base"]);
    // Decoys that a glob or an option parse would match.
    fx.write_bytes("a1b.txt", b"decoy\n");
    fx.write_bytes("x.txt", b"decoy\n");
    let names = ["-n", "a*b.txt", "[x].txt", "sp ace.txt", "ü.txt"];
    for name in names {
        fx.write_bytes(name, b"new\n");
    }
    let repo = open(&fx).await;
    for name in names {
        repo.stage(&strings(&[name])).await.unwrap();
    }
    let mut cached: Vec<String> = fx
        .git(&["diff", "--cached", "--name-only", "-z"])
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    cached.sort_unstable();
    let mut expected = strings(&names);
    expected.sort_unstable();
    assert_eq!(cached, expected);
    assert!(fx.git(&["status", "--porcelain"]).contains("?? a1b.txt"));
    assert!(fx.git(&["status", "--porcelain"]).contains("?? x.txt"));

    for name in names {
        repo.discard(&strings(&[name]), false).await.unwrap();
        assert!(!fx.root().join(name).exists(), "{name} must be deleted by discard");
    }
    assert_eq!(fx.git(&["diff", "--cached", "--name-only"]), "");
    assert!(fx.root().join("a1b.txt").exists());
    assert!(fx.root().join("x.txt").exists());
}

#[tokio::test]
async fn control_characters_in_a_path_are_invalid_input_and_change_nothing() {
    // The API takes `String`, so an invalid UTF-8 path cannot be built; a control character is the
    // closest rejected input.
    let fx = FixtureRepo::new();
    fx.write_bytes("ok.txt", b"ok\n");
    let repo = open(&fx).await;
    let before = status(&fx);
    let bad = strings(&["ok.txt", "a\nb.txt"]);
    assert!(matches!(repo.stage(&bad).await, Err(GitError::InvalidInput(_))));
    assert!(matches!(repo.unstage(&bad).await, Err(GitError::InvalidInput(_))));
    assert!(matches!(repo.discard(&bad, true).await, Err(GitError::InvalidInput(_))));
    assert_eq!(status(&fx), before);
    assert!(fx.root().join("ok.txt").exists());
}

#[tokio::test]
async fn ignore_paths_writes_escaped_lines_idempotently() {
    let fx = FixtureRepo::new();
    fx.write_bytes("base.txt", b"base\n");
    let _ = fx.git(&["add", "-A"]);
    let _ = fx.git(&["commit", "-q", "-m", "base"]);
    let files = ["a b.txt", "#x", "!y", "dir/z"];
    for f in files {
        fx.write_bytes(f, b"x\n");
    }
    let paths = strings(&files);
    let repo = open(&fx).await;
    repo.ignore_paths(&paths).unwrap();
    let written = std::fs::read(fx.root().join(".gitignore")).unwrap();
    assert_eq!(written, b"/a b.txt\n/\\#x\n/\\!y\n/dir/z\n");
    let listed = fx.git(&["status", "--porcelain"]);
    for f in files {
        assert!(!listed.lines().any(|l| l == format!("?? {f}")), "{f} still untracked: {listed}");
    }
    repo.ignore_paths(&paths).unwrap();
    assert_eq!(std::fs::read(fx.root().join(".gitignore")).unwrap(), written);
}

#[tokio::test]
async fn ignore_paths_refuses_a_symlinked_gitignore() {
    let fx = FixtureRepo::new();
    fx.write_bytes("base.txt", b"base\n");
    let _ = fx.git(&["add", "-A"]);
    let _ = fx.git(&["commit", "-q", "-m", "base"]);
    let target = TempDir::new().unwrap();
    let target_file = target.path().join("real");
    std::fs::write(&target_file, b"keep\n").unwrap();
    std::os::unix::fs::symlink(&target_file, fx.root().join(".gitignore")).unwrap();
    let repo = open(&fx).await;
    let err = repo.ignore_paths(&strings(&["q.txt"])).unwrap_err();
    assert!(matches!(err, GitError::InvalidInput(_)), "got {err:?}");
    assert_eq!(std::fs::read(&target_file).unwrap(), b"keep\n");
}

/// A symlink pre-planted at the old predictable temp name must not be followed: the temp file is created
/// exclusively (`O_EXCL`) under a unique name, so the victim keeps its bytes and `.gitignore` still lands.
#[tokio::test]
async fn ignore_paths_never_follows_a_planted_temp_symlink() {
    let fx = FixtureRepo::new();
    fx.write_bytes("base.txt", b"base\n");
    let _ = fx.git(&["add", "-A"]);
    let _ = fx.git(&["commit", "-q", "-m", "base"]);
    let victim = TempDir::new().unwrap();
    let victim_file = victim.path().join("victim");
    std::fs::write(&victim_file, b"keep me\n").unwrap();
    std::os::unix::fs::symlink(&victim_file, fx.root().join(".gitignore.dirigent-tmp")).unwrap();
    fx.write_bytes("q.txt", b"q\n");

    let repo = open(&fx).await;
    repo.ignore_paths(&strings(&["q.txt"])).unwrap();

    assert_eq!(std::fs::read(&victim_file).unwrap(), b"keep me\n", "the planted link target is untouched");
    assert_eq!(std::fs::read(fx.root().join(".gitignore")).unwrap(), b"/q.txt\n");
    assert!(
        std::fs::symlink_metadata(fx.root().join(".gitignore.dirigent-tmp"))
            .unwrap()
            .file_type()
            .is_symlink(),
        "the planted symlink itself is left alone"
    );
}

/// `discard` re-lists untracked paths itself: a path git does not report as untracked (here an empty directory,
/// which `git clean -d` would remove) is left alone even when the caller passes it with `include_untracked`.
#[tokio::test]
async fn discard_only_cleans_what_git_lists_as_untracked() {
    let fx = FixtureRepo::new();
    fx.write_bytes("a.txt", b"base\n");
    let _ = fx.git(&["add", "-A"]);
    let _ = fx.git(&["commit", "-q", "-m", "base"]);
    std::fs::create_dir(fx.root().join("emptydir")).unwrap();
    fx.write_bytes("u.txt", b"u\n");
    let repo = open(&fx).await;
    repo.discard(&strings(&["emptydir", "u.txt"]), true).await.unwrap();
    assert!(!fx.root().join("u.txt").exists(), "the untracked file is cleaned");
    assert!(fx.root().join("emptydir").is_dir(), "an empty directory is not an untracked path and must stay");
}
