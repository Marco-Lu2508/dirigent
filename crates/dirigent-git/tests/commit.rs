//! Acceptance tests 1 to 5 of GIT9: commit with staged changes, paths, hooks, message rules and identity.
//! Every expected value comes from the `git` CLI through the fixture.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use dirigent_git::commit::CommitSpec;
use dirigent_git::repo::Repo;
use dirigent_git::testkit::FixtureRepo;
use dirigent_git::{GitConfig, GitError, GitRunner};
use dirigent_types::git::GitAuthor;
use tempfile::TempDir;

/// A runner whose git home is a fresh temporary directory that outlives the test.
fn live_runner() -> Arc<GitRunner> {
    let home = TempDir::new().unwrap().keep().join("home");
    GitRunner::new(GitConfig { home, ..GitConfig::default() })
}

/// The identity passed as `author` in most tests; the fixture has no user configuration.
fn author() -> GitAuthor {
    GitAuthor { name: "Tester".into(), email: "tester@example.invalid".into() }
}

/// A commit request with the given message and the test identity.
fn spec(message: &str) -> CommitSpec {
    CommitSpec {
        message: message.into(),
        paths: Vec::new(),
        amend: false,
        allow_empty: false,
        signoff: false,
        author: Some(author()),
    }
}

/// Trimmed output of a `git` oracle call.
fn out(fx: &FixtureRepo, args: &[&str]) -> String {
    fx.git(args).trim().to_string()
}

/// Names listed by `git show --name-only` for `HEAD`, skipping blank lines.
fn head_files(fx: &FixtureRepo) -> Vec<String> {
    fx.git(&["show", "--name-only", "--format="])
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// Writes `marker`-touching hook script into the fixture's `pre-commit` hook; it prints `nope` and exits 1.
fn install_refusing_hook(fx: &FixtureRepo, marker: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let hook: PathBuf = fx.root().join(".git/hooks/pre-commit");
    let body = format!("#!/bin/sh\ntouch '{}'\necho nope\nexit 1\n", marker.display());
    std::fs::write(&hook, body).unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[tokio::test]
async fn staged_commit_matches_git_tree_and_file_count() {
    let fx = FixtureRepo::new();
    fx.write_bytes("a.txt", b"one\n");
    fx.write_bytes("dir/b.txt", b"two\n");
    let _ = fx.git(&["add", "-A"]);
    let twin = fx.twin();
    let _ = twin.git(&["commit", "-q", "-m", "first"]);
    let want_tree = out(&twin, &["rev-parse", "HEAD^{tree}"]);

    let runner = live_runner();
    let repo = Repo::open(&runner, fx.root()).await.unwrap();
    let got = repo.commit(&spec("first")).await.unwrap();

    // The oid differs from the twin because the runner does not pass fixed dates; it must match this repo's HEAD.
    assert_eq!(got.oid, out(&fx, &["rev-parse", "HEAD"]));
    assert_eq!(out(&fx, &["rev-parse", "HEAD^{tree}"]), want_tree);
    assert_eq!(got.committed_files as usize, head_files(&fx).len());
    assert_eq!(got.committed_files, 2);
}

#[tokio::test]
async fn paths_commit_only_named_files_and_keep_staged_extras() {
    // Scenario A: only a.txt is named; b.txt stays modified in the work tree.
    let fx = FixtureRepo::new();
    fx.write_bytes("a.txt", b"a\n");
    fx.write_bytes("b.txt", b"b\n");
    let _ = fx.git(&["add", "-A"]);
    let _ = fx.git(&["commit", "-q", "-m", "base"]);
    fx.write_bytes("a.txt", b"a2\n");
    fx.write_bytes("b.txt", b"b2\n");
    let runner = live_runner();
    let repo = Repo::open(&runner, fx.root()).await.unwrap();
    let mut req = spec("only a");
    req.paths = vec!["a.txt".into()];
    let got = repo.commit(&req).await.unwrap();
    assert_eq!(head_files(&fx), vec!["a.txt".to_string()]);
    assert_eq!(got.committed_files, 1);
    assert!(out(&fx, &["status", "--porcelain"]).contains("b.txt"));

    // Scenario B: c.txt is already staged, so the commit includes it too (Codeg rule).
    let fx = FixtureRepo::new();
    fx.write_bytes("a.txt", b"a\n");
    let _ = fx.git(&["add", "-A"]);
    let _ = fx.git(&["commit", "-q", "-m", "base"]);
    fx.write_bytes("a.txt", b"a2\n");
    fx.write_bytes("c.txt", b"c\n");
    let _ = fx.git(&["add", "c.txt"]);
    let repo = Repo::open(&runner, fx.root()).await.unwrap();
    let mut req = spec("a and staged c");
    req.paths = vec!["a.txt".into()];
    let got = repo.commit(&req).await.unwrap();
    assert_eq!(got.committed_files, 2);
    assert_eq!(head_files(&fx), vec!["a.txt".to_string(), "c.txt".to_string()]);
}

#[tokio::test]
async fn refused_commit_unstages_only_what_this_call_staged() {
    let fx = FixtureRepo::new();
    fx.write_bytes("base.txt", b"base\n");
    let _ = fx.git(&["add", "-A"]);
    let _ = fx.git(&["commit", "-q", "-m", "base"]);
    // p.txt is staged before the call; new.txt is staged by the call.
    fx.write_bytes("p.txt", b"p\n");
    let _ = fx.git(&["add", "p.txt"]);
    fx.write_bytes("new.txt", b"n\n");
    let marker_dir = TempDir::new().unwrap();
    let marker = marker_dir.path().join("hook-ran");
    install_refusing_hook(&fx, &marker);

    let runner = live_runner();
    let repo = Repo::open(&runner, fx.root()).await.unwrap();
    let mut req = spec("refused");
    req.paths = vec!["new.txt".into()];
    let err = repo.commit(&req).await.unwrap_err();
    assert!(matches!(&err, GitError::Failed { .. }), "got {err:?}");
    assert!(err.to_string().contains("nope"), "hook output missing: {err}");
    assert!(marker.exists(), "the hook must have run with run_hooks true");
    assert!(!out(&fx, &["ls-files", "--", "new.txt"]).contains("new.txt"), "new.txt stayed in the index");
    assert_eq!(out(&fx, &["diff", "--cached", "--name-only"]), "p.txt");

    // With hooks disabled the same commit succeeds and the hook does not run.
    let marker2 = marker_dir.path().join("hook-ran-again");
    install_refusing_hook(&fx, &marker2);
    runner.set_policy(false, false);
    let got = repo.commit(&req).await.unwrap();
    assert_eq!(got.committed_files, 2);
    assert!(!marker2.exists(), "the hook must not run with run_hooks false");
}

#[tokio::test]
async fn amend_allow_empty_signoff_and_message_rules() {
    let fx = FixtureRepo::new();
    fx.write_bytes("a.txt", b"a\n");
    let _ = fx.git(&["add", "-A"]);
    let runner = live_runner();
    let repo = Repo::open(&runner, fx.root()).await.unwrap();
    repo.commit(&spec("first")).await.unwrap();
    let tree_before = out(&fx, &["rev-parse", "HEAD^{tree}"]);

    // Amend changes the message and keeps the tree.
    repo.commit(&CommitSpec { amend: true, ..spec("reworded") }).await.unwrap();
    assert_eq!(out(&fx, &["log", "-1", "--format=%s"]), "reworded");
    assert_eq!(out(&fx, &["rev-parse", "HEAD^{tree}"]), tree_before);

    // allow_empty: nothing is staged; without the flag git refuses, with it the commit is made.
    assert!(matches!(repo.commit(&spec("empty")).await, Err(GitError::Failed { .. })));
    let before = out(&fx, &["rev-parse", "HEAD"]);
    repo.commit(&CommitSpec { allow_empty: true, ..spec("empty") }).await.unwrap();
    assert_ne!(out(&fx, &["rev-parse", "HEAD"]), before);

    // signoff appends the trailer.
    fx.write_bytes("s.txt", b"s\n");
    let _ = fx.git(&["add", "-A"]);
    repo.commit(&CommitSpec { signoff: true, ..spec("signed") }).await.unwrap();
    assert!(out(&fx, &["log", "-1", "--format=%B"]).contains("Signed-off-by:"));

    // Length and NUL limits are InvalidInput and change nothing.
    let head = out(&fx, &["rev-parse", "HEAD"]);
    let too_long = "x".repeat(20_001);
    assert!(matches!(repo.commit(&spec(&too_long)).await, Err(GitError::InvalidInput(_))));
    assert!(matches!(repo.commit(&spec("a\0b")).await, Err(GitError::InvalidInput(_))));
    assert_eq!(out(&fx, &["rev-parse", "HEAD"]), head);

    // Comment lines are stripped: the stored message is exactly the subject.
    fx.write_bytes("c.txt", b"c\n");
    let _ = fx.git(&["add", "-A"]);
    repo.commit(&spec("subject\n\n# not a comment\n")).await.unwrap();
    let raw = fx.git(&["cat-file", "-p", "HEAD"]);
    let body = &raw[raw.find("\n\n").unwrap() + 2..];
    assert_eq!(body, "subject\n");
}
