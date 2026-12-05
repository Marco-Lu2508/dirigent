//! Acceptance tests 1 to 5 of GIT12: linked worktrees. The git CLI of the host is the oracle.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use dirigent_git::repo::Repo;
use dirigent_git::testkit::FixtureRepo;
use dirigent_git::worktree::{WorktreeAddSpec, default_worktree_dir};
use dirigent_git::{GitConfig, GitError, GitRunner};
use tempfile::TempDir;

/// A runner whose git home is a fresh temporary directory that outlives the test.
fn live_runner() -> Arc<GitRunner> {
    let home = TempDir::new().unwrap().keep().join("home");
    GitRunner::new(GitConfig { home, ..GitConfig::default() })
}

/// Opens the fixture as a [`Repo`].
async fn open(fixture: &FixtureRepo) -> Repo {
    Repo::open(&live_runner(), fixture.root()).await.unwrap()
}

/// Runs `git` in `dir` (read-only use) and returns its trimmed standard output.
fn git_in(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").current_dir(dir).env("LC_ALL", "C").args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Writes `file`, stages everything and commits with `msg`.
fn commit(fixture: &FixtureRepo, file: &str, content: &str, msg: &str) {
    fixture.write_bytes(file, content.as_bytes());
    let _ = fixture.git(&["add", "-A"]);
    let _ = fixture.git(&["commit", "-q", "-m", msg]);
}

/// Two commits on `main`, so `HEAD~1` exists.
fn two_commit_fixture() -> FixtureRepo {
    let fixture = FixtureRepo::new();
    commit(&fixture, "a.txt", "1\n", "first");
    commit(&fixture, "a.txt", "2\n", "second");
    fixture
}

/// `(path, branch, detached, locked)` per record of `git worktree list --porcelain`.
fn oracle(fixture: &FixtureRepo) -> Vec<(String, Option<String>, bool, bool)> {
    let text = fixture.git(&["worktree", "list", "--porcelain"]);
    let mut out = Vec::new();
    for block in text.split("\n\n").filter(|b| !b.trim().is_empty()) {
        let (mut path, mut branch, mut detached, mut locked) = (String::new(), None, false, false);
        for line in block.lines() {
            if let Some(p) = line.strip_prefix("worktree ") {
                path = p.to_string();
            } else if let Some(b) = line.strip_prefix("branch refs/heads/") {
                branch = Some(b.to_string());
            } else if line == "detached" {
                detached = true;
            } else if line.starts_with("locked") {
                locked = true;
            }
        }
        out.push((path, branch, detached, locked));
    }
    out
}

#[tokio::test]
async fn test1_worktrees_match_porcelain_oracle() {
    let fixture = two_commit_fixture();
    let base = TempDir::new().unwrap();
    let spaced = base.path().join("wt \u{e9} space");
    let detached = base.path().join("detached");
    let locked = base.path().join("locked");
    let _ = fixture.git(&["worktree", "add", "-q", "-b", "feat-x", spaced.to_str().unwrap()]);
    let _ = fixture.git(&["worktree", "add", "-q", "--detach", detached.to_str().unwrap()]);
    let _ = fixture.git(&["worktree", "add", "-q", "-b", "lk", locked.to_str().unwrap()]);
    let _ = fixture.git(&["worktree", "lock", locked.to_str().unwrap()]);
    let repo = open(&fixture).await;

    let list = repo.worktrees().await.unwrap();
    let ours: Vec<_> =
        list.iter().map(|w| (w.path.clone(), w.branch.clone(), w.detached, w.locked)).collect();
    assert_eq!(ours, oracle(&fixture));
    assert_eq!(list.len(), 4);
    assert!(list[0].main);
    assert!(list[1..].iter().all(|w| !w.main));
    assert!(list.iter().all(|w| w.project_id.is_none()));
    assert!(
        list.iter().any(|w| w.path.ends_with("wt \u{e9} space") && w.branch.as_deref() == Some("feat-x"))
    );
    assert!(list.iter().any(|w| w.path.ends_with("detached") && w.detached && w.branch.is_none()));
    assert!(list.iter().any(|w| w.path.ends_with("locked") && w.locked));
    assert!(list.iter().all(|w| !w.prunable));
}

#[tokio::test]
async fn test2_add_new_branch_conflicts_and_bad_inputs() {
    let fixture = two_commit_fixture();
    let repo = open(&fixture).await;
    let base = TempDir::new().unwrap();
    let parent = fixture.git(&["rev-parse", "HEAD~1"]).trim().to_string();

    let path = base.path().join("new");
    let spec = WorktreeAddSpec {
        branch: "feat".into(),
        new_branch: true,
        start: Some("HEAD~1".into()),
        path: path.clone(),
    };
    let entry = repo.worktree_add(&spec).await.unwrap();
    assert_eq!(entry.branch.as_deref(), Some("feat"));
    assert!(!entry.main);
    assert_eq!(entry.oid.as_deref(), Some(parent.as_str()));
    assert!(path.is_dir());
    assert_eq!(git_in(&path, &["rev-parse", "HEAD"]), parent);

    let again = WorktreeAddSpec { path: base.path().join("again"), ..spec.clone() };
    let err = repo.worktree_add(&again).await.unwrap_err();
    assert!(err.is_conflict(), "{err:?}");
    assert!(!base.path().join("again").exists());

    let taken = base.path().join("taken");
    std::fs::create_dir(&taken).unwrap();
    std::fs::write(taken.join("keep.txt"), b"x").unwrap();
    let spec3 =
        WorktreeAddSpec { branch: "other".into(), new_branch: true, start: None, path: taken.clone() };
    let err = repo.worktree_add(&spec3).await.unwrap_err();
    assert!(matches!(err, GitError::InvalidInput(_)), "{err:?}");
    assert_eq!(std::fs::read(taken.join("keep.txt")).unwrap(), b"x");
    assert_eq!(fixture.git(&["branch", "--list", "other"]).trim(), "");

    let spec4 =
        WorktreeAddSpec { branch: "-x".into(), new_branch: true, start: None, path: base.path().join("x") };
    let err = repo.worktree_add(&spec4).await.unwrap_err();
    assert!(matches!(err, GitError::InvalidInput(_)), "{err:?}");
    assert!(!base.path().join("x").exists());
}

/// A linked worktree on branch `wd` with one committed file, edited in place and one untracked file.
async fn dirty_linked(fixture: &FixtureRepo, base: &Path) -> (Repo, std::path::PathBuf) {
    let repo = open(fixture).await;
    let path = base.join("dirty");
    let spec = WorktreeAddSpec { branch: "wd".into(), new_branch: true, start: None, path: path.clone() };
    repo.worktree_add(&spec).await.unwrap();
    std::fs::write(path.join("a.txt"), b"changed\n").unwrap();
    std::fs::write(path.join("new.txt"), b"fresh\n").unwrap();
    (repo, path)
}

#[tokio::test]
async fn test3_dirty_files_of_linked_tree_only() {
    let fixture = two_commit_fixture();
    let base = TempDir::new().unwrap();
    let (repo, path) = dirty_linked(&fixture, base.path()).await;

    let mut dirty = repo.worktree_dirty_files(&path).await.unwrap();
    dirty.sort();
    assert_eq!(dirty, vec!["a.txt".to_string(), "new.txt".to_string()]);

    let main = fixture.root().to_path_buf();
    let err = repo.worktree_dirty_files(&main).await.unwrap_err();
    assert!(matches!(err, GitError::InvalidInput(_)), "main: {err:?}");

    let unrelated = TempDir::new().unwrap();
    let err = repo.worktree_dirty_files(unrelated.path()).await.unwrap_err();
    assert!(matches!(err, GitError::InvalidInput(_)), "unrelated: {err:?}");
}

#[tokio::test]
async fn test4_remove_refuses_dirty_without_force_and_main() {
    let fixture = two_commit_fixture();
    let base = TempDir::new().unwrap();
    let (repo, path) = dirty_linked(&fixture, base.path()).await;

    let err = repo.worktree_remove(&path, false).await.unwrap_err();
    assert!(err.is_conflict(), "{err:?}");
    assert!(path.is_dir());
    assert!(
        repo.worktrees().await.unwrap().iter().any(|w| Path::new(&w.path) == path.canonicalize().unwrap())
    );

    let err = repo.worktree_remove(fixture.root(), true).await.unwrap_err();
    assert!(matches!(err, GitError::InvalidInput(_)), "main: {err:?}");
    assert!(fixture.root().join("a.txt").is_file());

    repo.worktree_remove(&path, true).await.unwrap();
    assert!(!path.exists());
    let canonical = path.canonicalize().unwrap_or(path.clone());
    assert!(!repo.worktrees().await.unwrap().iter().any(|w| Path::new(&w.path) == canonical));
}

#[test]
fn test5_default_dir_slugs() {
    let data = Path::new("/data");
    let dir = |slug: &str| default_worktree_dir(data, "proj", slug);
    assert_eq!(dir("feat/login page"), Path::new("/data/worktrees/proj/feat-login-page"));
    assert_eq!(dir(".."), Path::new("/data/worktrees/proj/wt"));
    assert_eq!(dir("---"), Path::new("/data/worktrees/proj/wt"));
    let long = "a".repeat(100);
    assert_eq!(dir(&long).file_name().unwrap().len(), 60);
}
