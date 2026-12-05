//! Acceptance tests 6 and 7 of GIT9: commit log paging and filters, reset preview and reset.
//! Every expected value comes from the `git` CLI through the fixture.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use dirigent_git::commit::{LogQuery, ResetMode};
use dirigent_git::repo::Repo;
use dirigent_git::testkit::FixtureRepo;
use dirigent_git::{GitConfig, GitError, GitRunner};
use std::sync::Arc;
use tempfile::TempDir;

/// A runner whose git home is a fresh temporary directory that outlives the test.
fn live_runner() -> Arc<GitRunner> {
    let home = TempDir::new().unwrap().keep().join("home");
    GitRunner::new(GitConfig { home, ..GitConfig::default() })
}

/// Trimmed output of a `git` oracle call.
fn out(fx: &FixtureRepo, args: &[&str]) -> String {
    fx.git(args).trim().to_string()
}

/// Seven commits on `main` (five linear, one feature commit by another author, one merge) plus tag `v1` on the tip.
fn seven_commit_repo() -> FixtureRepo {
    let fx = FixtureRepo::new();
    for i in 1..=5 {
        fx.write_bytes("f.txt", format!("v{i}\n").as_bytes());
        let _ = fx.git(&["add", "-A"]);
        let _ = fx.git(&["commit", "-q", "-m", &format!("c{i}")]);
    }
    let _ = fx.git(&["checkout", "-q", "-b", "feature"]);
    fx.write_bytes("g.txt", b"g\n");
    let _ = fx.git(&["add", "-A"]);
    let _ = fx.git(&["commit", "-q", "--author=Alice <alice@example.invalid>", "-m", "feat"]);
    let _ = fx.git(&["checkout", "-q", "main"]);
    fx.write_bytes("h.txt", b"h\n");
    let _ = fx.git(&["add", "-A"]);
    let _ = fx.git(&["commit", "-q", "-m", "c6"]);
    let _ = fx.git(&["merge", "-q", "--no-ff", "-m", "merge", "feature"]);
    let _ = fx.git(&["tag", "v1"]);
    fx
}

fn query(limit: u32) -> LogQuery {
    LogQuery { rev: None, path: None, author: None, offset: 0, limit }
}

#[tokio::test]
async fn log_pages_filters_and_matches_git_order() {
    let fx = seven_commit_repo();
    let runner = live_runner();
    let repo = Repo::open(&runner, fx.root()).await.unwrap();

    let all: Vec<String> =
        out(&fx, &["log", "--date-order", "--format=%H"]).lines().map(str::to_string).collect();
    assert_eq!(all.len(), 8, "sanity: 7 commits on main plus the feature commit");

    let first = repo.log(&query(3)).await.unwrap();
    assert_eq!(first.commits.len(), 3);
    assert!(first.has_more);
    let rest = repo.log(&LogQuery { offset: 3, ..query(10) }).await.unwrap();
    assert_eq!(rest.commits.len(), 5);
    assert!(!rest.has_more);

    let whole = repo.log(&query(200)).await.unwrap();
    let oids: Vec<String> = whole.commits.iter().map(|c| c.oid.clone()).collect();
    assert_eq!(oids, all);

    let none = repo.log(&LogQuery { author: Some("A.".into()), ..query(50) }).await.unwrap();
    assert!(none.commits.is_empty(), "fixed string 'A.' matches nothing");
    let some = repo.log(&LogQuery { author: Some("A".into()), ..query(50) }).await.unwrap();
    assert!(!some.commits.is_empty(), "'A' matches Alice, case-insensitively");

    let by_path = repo.log(&LogQuery { path: Some("g.txt".into()), ..query(50) }).await.unwrap();
    let want_path: Vec<String> =
        out(&fx, &["log", "--format=%H", "--", "g.txt"]).lines().map(str::to_string).collect();
    let got_path: Vec<String> = by_path.commits.iter().map(|c| c.oid.clone()).collect();
    assert_eq!(got_path, want_path);

    let tip = &whole.commits[0];
    assert_eq!(tip.parents.len(), 2, "the tip is the merge");
    assert!(tip.refs.iter().any(|r| r == "main"), "refs: {:?}", tip.refs);
    assert!(tip.refs.iter().any(|r| r == "tag: v1"), "refs: {:?}", tip.refs);
}

#[tokio::test]
async fn log_on_unborn_branch_is_empty() {
    let fx = FixtureRepo::new();
    let runner = live_runner();
    let repo = Repo::open(&runner, fx.root()).await.unwrap();
    let page = repo.log(&query(10)).await.unwrap();
    assert_eq!(page.commits.len(), 0);
    assert!(!page.has_more);
}

#[tokio::test]
async fn reset_preview_is_read_only_and_reset_matches_git() {
    let fx = seven_commit_repo();
    let twin = fx.twin();
    // Dirty tracked file: a hard reset would lose it.
    fx.write_bytes("f.txt", b"dirty\n");
    let before = out(&fx, &["rev-parse", "HEAD"]);
    let runner = live_runner();
    let repo = Repo::open(&runner, fx.root()).await.unwrap();

    let preview = repo.reset_preview("HEAD~2", ResetMode::Hard).await.unwrap();
    // HEAD is a merge here, so HEAD ^HEAD~2 is 3 commits (the merge, c6, feat), not 2; the oracle decides.
    let want: Vec<String> =
        out(&fx, &["log", "--format=%H", "HEAD", "^HEAD~2"]).lines().map(str::to_string).collect();
    let got: Vec<String> = preview.lost_commits.iter().map(|c| c.oid.clone()).collect();
    assert_eq!(got, want);
    assert_eq!(got.len(), 3);
    assert!(preview.lost_files.iter().any(|f| f == "f.txt"), "{:?}", preview.lost_files);
    assert_eq!(out(&fx, &["rev-parse", "HEAD"]), before, "preview changes nothing");

    repo.reset("HEAD~2", ResetMode::Hard).await.unwrap();
    let _ = twin.git(&["reset", "-q", "--hard", "HEAD~2"]);
    assert_eq!(out(&fx, &["rev-parse", "HEAD"]), out(&twin, &["rev-parse", "HEAD"]));
    assert_eq!(out(&fx, &["status", "--porcelain"]), out(&twin, &["status", "--porcelain"]));
}

#[tokio::test]
async fn soft_keeps_index_and_mixed_keeps_work_tree() {
    let fx = seven_commit_repo();
    fx.write_bytes("staged.txt", b"s\n");
    let _ = fx.git(&["add", "staged.txt"]);
    let runner = live_runner();
    let repo = Repo::open(&runner, fx.root()).await.unwrap();
    repo.reset("HEAD~1", ResetMode::Soft).await.unwrap();
    assert!(out(&fx, &["diff", "--cached", "--name-only"]).contains("staged.txt"), "soft keeps the index");

    let fx = seven_commit_repo();
    fx.write_bytes("f.txt", b"work\n");
    let repo = Repo::open(&runner, fx.root()).await.unwrap();
    repo.reset("HEAD~1", ResetMode::Mixed).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(fx.root().join("f.txt")).unwrap(),
        "work\n",
        "mixed keeps the work tree"
    );
}

#[tokio::test]
async fn reset_rejects_option_like_revisions() {
    let fx = seven_commit_repo();
    let runner = live_runner();
    let repo = Repo::open(&runner, fx.root()).await.unwrap();
    let before = out(&fx, &["rev-parse", "HEAD"]);
    assert!(matches!(repo.reset("--hard", ResetMode::Hard).await, Err(GitError::InvalidInput(_))));
    assert!(matches!(repo.reset_preview("--hard", ResetMode::Hard).await, Err(GitError::InvalidInput(_))));
    assert_eq!(out(&fx, &["rev-parse", "HEAD"]), before);
}
