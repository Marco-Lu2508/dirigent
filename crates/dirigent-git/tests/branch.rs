//! Acceptance tests 1 to 4 of GIT10: branch listing, creation, checkout and deletion.
//! The git CLI of the host is the oracle.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::sync::Arc;

use dirigent_git::branch::CheckoutOutcome;
use dirigent_git::repo::Repo;
use dirigent_git::testkit::FixtureRepo;
use dirigent_git::{GitConfig, GitError, GitRunner};
use tempfile::TempDir;

/// A runner whose git home is a fresh temporary directory that outlives the test.
fn live_runner() -> Arc<GitRunner> {
    let home = TempDir::new().unwrap().keep().join("home");
    GitRunner::new(GitConfig { home, ..GitConfig::default() })
}

/// Writes `file` with `content`, stages everything and commits with `msg`.
fn commit(fixture: &FixtureRepo, file: &str, content: &str, msg: &str) {
    fixture.write_bytes(file, content.as_bytes());
    let _ = fixture.git(&["add", "-A"]);
    let _ = fixture.git(&["commit", "-q", "-m", msg]);
}

/// Opens the fixture as a [`Repo`].
async fn open(fixture: &FixtureRepo) -> Repo {
    Repo::open(&live_runner(), fixture.root()).await.unwrap()
}

/// Two commits on `main`, so `HEAD~1` exists.
fn two_commit_fixture() -> FixtureRepo {
    let fixture = FixtureRepo::new();
    commit(&fixture, "a.txt", "1\n", "first");
    commit(&fixture, "a.txt", "2\n", "second");
    fixture
}

#[tokio::test]
async fn test1_branches_match_git_oracle() {
    let fixture = two_commit_fixture();
    let _ = fixture.git(&["branch", "feat"]);
    let _ = fixture.git(&["branch", "up"]);
    let _ = fixture.git(&["config", "branch.up.remote", "."]);
    let _ = fixture.git(&["config", "branch.up.merge", "refs/heads/main"]);
    let _ = fixture.git(&["update-ref", "refs/remotes/origin/x", "HEAD"]);
    let wt_path = fixture.linked_worktree("wtb");
    let repo = open(&fixture).await;

    let list = repo.branches().await.unwrap();
    let oracle = fixture.git(&["for-each-ref", "--format=%(refname:short) %(objectname)", "refs/heads"]);
    let ours: Vec<String> = list.local.iter().map(|b| format!("{} {}", b.name, b.oid)).collect();
    let theirs: Vec<String> = oracle.lines().map(str::to_string).collect();
    assert_eq!(ours, theirs);
    assert_eq!(list.current.as_deref(), Some("main"));
    assert_eq!(list.local.iter().find(|b| b.name == "up").unwrap().upstream.as_deref(), Some("main"));
    let wtb = list.local.iter().find(|b| b.name == "wtb").unwrap();
    assert_eq!(wtb.worktree.as_deref(), Some(wt_path.to_string_lossy().as_ref()));
    assert!(list.local.iter().find(|b| b.name == "feat").unwrap().worktree.is_none());
    assert_eq!(list.remote.len(), 1);
    assert_eq!(list.remote[0].name, "origin/x");
}

#[tokio::test]
async fn test2_create_from_parent_and_reject_bad_names() {
    let fixture = two_commit_fixture();
    let repo = open(&fixture).await;
    let parent = fixture.git(&["rev-parse", "HEAD~1"]).trim().to_string();

    repo.create_branch("from-parent", Some("HEAD~1"), true).await.unwrap();
    assert_eq!(repo.head().await.unwrap().branch.as_deref(), Some("from-parent"));
    assert_eq!(repo.head().await.unwrap().oid.as_deref(), Some(parent.as_str()));

    let before = fixture.git(&["for-each-ref"]);
    for bad in ["-x", "a..b", "a b", "refs/heads/x"] {
        let err = repo.create_branch(bad, None, false).await.unwrap_err();
        assert!(matches!(err, GitError::InvalidInput(_)), "{bad}: {err:?}");
    }
    assert_eq!(fixture.git(&["for-each-ref"]), before);
}

#[tokio::test]
async fn test3_checkout_conflict_worktree_remote_and_oid() {
    let fixture = two_commit_fixture();
    commit(&fixture, "f.txt", "a\n", "f base");
    let _ = fixture.git(&["branch", "other"]);
    let _ = fixture.git(&["checkout", "-q", "other"]);
    commit(&fixture, "f.txt", "b\n", "f other");
    let _ = fixture.git(&["checkout", "-q", "main"]);
    let repo = open(&fixture).await;

    // Dirty conflicting file: switch refused, HEAD unchanged.
    fixture.write_bytes("f.txt", b"dirty\n");
    let err = repo.checkout("other").await.unwrap_err();
    assert!(matches!(err, GitError::Conflict(_)), "{err:?}");
    assert_eq!(repo.head().await.unwrap().branch.as_deref(), Some("main"));
    let _ = fixture.git(&["checkout", "-q", "--", "f.txt"]);

    // Branch checked out in another worktree: reported, HEAD unchanged.
    let wt_path = fixture.linked_worktree("wtb");
    let outcome = repo.checkout("wtb").await.unwrap();
    assert_eq!(outcome, CheckoutOutcome::OtherWorktree(wt_path.to_string_lossy().into_owned()));
    assert_eq!(repo.head().await.unwrap().branch.as_deref(), Some("main"));

    // Remote-tracking name creates a tracking local branch. Git needs `origin` configured as a remote
    // for `--track` to set up tracking; the URL is local and nothing is fetched.
    let _ = fixture.git(&["config", "remote.origin.url", fixture.root().to_string_lossy().as_ref()]);
    let _ = fixture.git(&["config", "remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"]);
    let _ = fixture.git(&["update-ref", "refs/remotes/origin/x", "HEAD"]);
    assert_eq!(repo.checkout("origin/x").await.unwrap(), CheckoutOutcome::Switched);
    assert_eq!(repo.head().await.unwrap().branch.as_deref(), Some("x"));
    assert_eq!(fixture.git(&["config", "branch.x.merge"]).trim(), "refs/heads/x");

    // Object id detaches.
    let oid = fixture.git(&["rev-parse", "HEAD~1"]).trim().to_string();
    assert_eq!(repo.checkout(&oid).await.unwrap(), CheckoutOutcome::Switched);
    assert!(repo.head().await.unwrap().detached);

    // A flag-shaped name is refused before git runs.
    assert!(matches!(repo.checkout("--detach").await, Err(GitError::InvalidInput(_))));
}

#[tokio::test]
async fn test4_delete_refuses_unmerged_and_protects_current_and_worktree() {
    let fixture = two_commit_fixture();
    let _ = fixture.git(&["checkout", "-q", "-b", "u"]);
    commit(&fixture, "u1.txt", "1\n", "u one");
    commit(&fixture, "u2.txt", "2\n", "u two");
    let _ = fixture.git(&["checkout", "-q", "main"]);
    let wt_path = fixture.linked_worktree("wtb");
    let repo = open(&fixture).await;

    let err = repo.delete_branch("u", false).await.unwrap_err();
    assert!(matches!(err, GitError::Conflict(_)), "{err:?}");
    assert!(fixture.git(&["branch", "--list", "u"]).contains('u'));

    let preview = repo.delete_branch_preview("u").await.unwrap();
    assert_eq!(preview.len(), 2);
    assert_eq!(preview[0].subject, "u two");

    repo.delete_branch("u", true).await.unwrap();
    assert_eq!(fixture.git(&["branch", "--list", "u"]).trim(), "");

    assert!(matches!(repo.delete_branch("main", true).await, Err(GitError::InvalidInput(_))));
    assert!(matches!(repo.delete_branch("wtb", true).await, Err(GitError::InvalidInput(_))));
    drop(wt_path);
}
