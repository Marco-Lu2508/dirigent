//! Acceptance tests 1 to 5 of GIT11: stash push, list, apply, pop, drop and clear.
//! The git CLI of the host is the oracle.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::sync::Arc;

use dirigent_git::repo::Repo;
use dirigent_git::testkit::FixtureRepo;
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

/// Writes `file` with `content`, stages everything and commits with `msg`.
fn commit(fixture: &FixtureRepo, file: &str, content: &str, msg: &str) {
    fixture.write_bytes(file, content.as_bytes());
    let _ = fixture.git(&["add", "-A"]);
    let _ = fixture.git(&["commit", "-q", "-m", msg]);
}

/// Two tracked files committed on `main`: `a.txt` and `b.txt`.
fn base_fixture() -> FixtureRepo {
    let fixture = FixtureRepo::new();
    commit(&fixture, "a.txt", "a1\n", "a base");
    commit(&fixture, "b.txt", "b1\n", "b base");
    fixture
}

/// The oracle's stash list as `(index, branch, message)`, parsed from `git stash list`.
fn oracle_entries(fixture: &FixtureRepo) -> Vec<(u32, String, String)> {
    fixture
        .git(&["stash", "list", "--format=%gd%x1f%gs"])
        .lines()
        .map(|line| {
            let (sel, subject) = line.split_once('\u{1f}').unwrap();
            let index: u32 = sel.strip_prefix("stash@{").unwrap().strip_suffix('}').unwrap().parse().unwrap();
            let rest = subject.strip_prefix("WIP on ").or_else(|| subject.strip_prefix("On ")).unwrap();
            let (branch, message) = rest.split_once(": ").unwrap();
            (index, branch.to_string(), message.to_string())
        })
        .collect()
}

#[tokio::test]
async fn test1_push_flags_and_list_match_oracle() {
    let fixture = base_fixture();
    fixture.write_bytes("a.txt", b"a2\n");
    fixture.write_bytes("b.txt", b"b2\n");
    let _ = fixture.git(&["add", "b.txt"]);
    fixture.write_bytes("u.txt", b"untracked\n");
    let twin = fixture.twin();
    let _ = twin.git(&["stash", "push", "-m", "msg one"]);
    let repo = open(&fixture).await;

    let list = repo.stash_push(Some("msg one"), false, false).await.unwrap();
    let ours: Vec<(u32, String, String)> =
        list.entries.iter().map(|e| (e.index, e.branch.clone(), e.message.clone())).collect();
    assert_eq!(ours, oracle_entries(&twin));
    assert_eq!(fixture.git(&["status", "--porcelain"]), "?? u.txt\n");
    assert_eq!(std::fs::read_to_string(fixture.root().join("a.txt")).unwrap(), "a1\n");
    assert_eq!(std::fs::read_to_string(fixture.root().join("b.txt")).unwrap(), "b1\n");
    assert!(fixture.root().join("u.txt").exists());

    // include_untracked removes the untracked file as well.
    let other = base_fixture();
    other.write_bytes("u.txt", b"untracked\n");
    let repo_other = open(&other).await;
    repo_other.stash_push(None, true, false).await.unwrap();
    assert!(!other.root().join("u.txt").exists());

    // keep_index keeps the staged change in the index.
    let kept = base_fixture();
    kept.write_bytes("b.txt", b"b2\n");
    let _ = kept.git(&["add", "b.txt"]);
    kept.write_bytes("a.txt", b"a2\n");
    let repo_kept = open(&kept).await;
    repo_kept.stash_push(None, false, true).await.unwrap();
    assert_eq!(kept.git(&["diff", "--cached", "--name-only"]), "b.txt\n");
    assert_eq!(std::fs::read_to_string(kept.root().join("b.txt")).unwrap(), "b2\n");
}

#[tokio::test]
async fn test2_apply_keeps_pop_drops_and_drop_shifts() {
    let fixture = base_fixture();
    fixture.write_bytes("a.txt", b"first\n");
    let repo = open(&fixture).await;
    repo.stash_push(Some("first"), false, false).await.unwrap();
    fixture.write_bytes("a.txt", b"second\n");
    repo.stash_push(Some("second"), false, false).await.unwrap();

    // Apply restores the change and keeps the entry.
    let res = repo.stash_apply(0).await.unwrap();
    assert!(res.completed);
    assert_eq!(std::fs::read_to_string(fixture.root().join("a.txt")).unwrap(), "second\n");
    assert_eq!(repo.stash_list().await.unwrap().entries.len(), 2);
    let _ = fixture.git(&["checkout", "-q", "--", "a.txt"]);

    // Pop restores and drops the entry.
    let res = repo.stash_pop(0).await.unwrap();
    assert!(res.completed);
    assert_eq!(std::fs::read_to_string(fixture.root().join("a.txt")).unwrap(), "second\n");
    assert_eq!(repo.stash_list().await.unwrap().entries.len(), 1);

    // Dropping entry 0 of two moves the old entry 1 up to 0.
    fixture.write_bytes("a.txt", b"third\n");
    repo.stash_push(Some("third"), false, false).await.unwrap();
    fixture.write_bytes("a.txt", b"fourth\n");
    repo.stash_push(Some("fourth"), false, false).await.unwrap();
    repo.stash_drop(0).await.unwrap();
    let list = repo.stash_list().await.unwrap();
    assert_eq!(list.entries[0].index, 0);
    assert_eq!(list.entries[0].message, "third");
    assert_eq!(list.entries.len(), 2);
    assert_eq!(oracle_entries(&fixture)[0].2, "third");
}

#[tokio::test]
async fn test3_pop_conflict_keeps_stash_and_reports_path() {
    let fixture = base_fixture();
    fixture.write_bytes("a.txt", b"stashed\n");
    let repo = open(&fixture).await;
    repo.stash_push(Some("conflict"), false, false).await.unwrap();
    commit(&fixture, "a.txt", "upstream\n", "a upstream");

    let res = repo.stash_pop(0).await.unwrap();
    assert!(!res.completed);
    assert_eq!(res.conflicts, vec!["a.txt".to_string()]);
    assert_eq!(repo.stash_list().await.unwrap().entries.len(), 1);
}

#[tokio::test]
async fn test4_refusals_are_typed_errors() {
    let fixture = base_fixture();
    let repo = open(&fixture).await;

    // Nothing to save.
    let err = repo.stash_push(None, false, false).await.unwrap_err();
    assert!(matches!(err, GitError::Conflict(_)), "{err:?}");
    assert_eq!(repo.stash_list().await.unwrap().entries.len(), 0);

    // A newline in the message.
    fixture.write_bytes("a.txt", b"x\n");
    let err = repo.stash_push(Some("a\nb"), false, false).await.unwrap_err();
    assert!(matches!(err, GitError::InvalidInput(_)), "{err:?}");

    // Two entries, drop index 5.
    repo.stash_push(Some("one"), false, false).await.unwrap();
    fixture.write_bytes("a.txt", b"y\n");
    repo.stash_push(Some("two"), false, false).await.unwrap();
    let err = repo.stash_drop(5).await.unwrap_err();
    assert!(matches!(err, GitError::InvalidInput(_)), "{err:?}");
    assert_eq!(repo.stash_list().await.unwrap().entries.len(), 2);
}

#[tokio::test]
async fn test5_clear_empties_list() {
    let fixture = base_fixture();
    let repo = open(&fixture).await;
    fixture.write_bytes("a.txt", b"x\n");
    repo.stash_push(Some("one"), false, false).await.unwrap();
    fixture.write_bytes("a.txt", b"y\n");
    repo.stash_push(Some("two"), false, false).await.unwrap();
    repo.stash_clear().await.unwrap();
    assert_eq!(repo.stash_list().await.unwrap().entries.len(), 0);
    assert_eq!(fixture.git(&["stash", "list"]), "");
}
