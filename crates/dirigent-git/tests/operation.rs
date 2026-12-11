//! Acceptance tests of GIT13: merge, rebase, continue and abort. The git CLI of the host is the oracle.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use dirigent_git::repo::Repo;
use dirigent_git::testkit::FixtureRepo;
use dirigent_git::{GitConfig, GitError, GitRunner, MergeSpec};
use dirigent_types::git::{GitAuthor, OperationKind};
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

/// Tree object id of `rev` in the fixture.
fn tree_of(fixture: &FixtureRepo, rev: &str) -> String {
    fixture.git(&["rev-parse", &format!("{rev}^{{tree}}")]).trim().to_string()
}

/// Repository-local identity for commits made by the library. The runner clears the environment, so
/// `merge` and `continue_op` need the identity in the repository config, as a user's own repo has.
fn ident(fixture: &FixtureRepo) {
    let _ = fixture.git(&["config", "user.name", "T"]);
    let _ = fixture.git(&["config", "user.email", "t@example.invalid"]);
}

/// `main` with `a.txt`, and branch `feat` with one commit adding `b.txt`; `main` is unchanged, so fast-forward is possible.
fn ff_fixture() -> FixtureRepo {
    let fixture = FixtureRepo::new();
    ident(&fixture);
    commit(&fixture, "a.txt", "1\n", "base");
    let _ = fixture.git(&["checkout", "-q", "-b", "feat"]);
    commit(&fixture, "b.txt", "b\n", "feat");
    let _ = fixture.git(&["checkout", "-q", "main"]);
    fixture
}

/// `main` and `feat` diverged with non-overlapping files, so a real merge commit is needed.
fn diverged_fixture() -> FixtureRepo {
    let fixture = ff_fixture();
    commit(&fixture, "c.txt", "c\n", "main");
    fixture
}

#[tokio::test]
async fn test1_clean_merge_matches_cli_and_flags() {
    // Clean merge of a diverged branch: same tree as the CLI on a twin.
    let fixture = diverged_fixture();
    let twin = fixture.twin();
    let _ = twin.git(&["merge", "-q", "--no-edit", "feat"]);
    let repo = open(&fixture).await;
    let result =
        repo.merge(&MergeSpec { rev: "feat".into(), no_ff: false, squash: false }, None).await.unwrap();
    assert!(result.completed);
    assert_eq!(result.conflicts, Vec::<String>::new());
    assert_eq!(tree_of(&fixture, "HEAD"), tree_of(&twin, "HEAD"));
    assert_eq!(repo.operation_state().await.unwrap(), None);

    // no_ff on a fast-forwardable branch makes a merge commit with two parents.
    let ff = ff_fixture();
    let repo = open(&ff).await;
    let result =
        repo.merge(&MergeSpec { rev: "feat".into(), no_ff: true, squash: false }, None).await.unwrap();
    assert!(result.completed);
    let parents = ff.git(&["rev-list", "--parents", "-n1", "HEAD"]);
    assert_eq!(parents.split_whitespace().count(), 3, "{parents}");

    // squash leaves the changes staged, no merge commit and no MERGE_HEAD.
    let sq = ff_fixture();
    let repo = open(&sq).await;
    let before = sq.git(&["rev-parse", "HEAD"]);
    let result =
        repo.merge(&MergeSpec { rev: "feat".into(), no_ff: false, squash: true }, None).await.unwrap();
    assert!(result.completed);
    assert_eq!(sq.git(&["rev-parse", "HEAD"]), before);
    assert!(sq.git(&["diff", "--cached", "--name-only"]).contains("b.txt"));
    // A staged squash waits for its commit: it is a merge in progress even without MERGE_HEAD.
    assert_eq!(repo.operation_state().await.unwrap(), Some(OperationKind::Merge));
}

#[tokio::test]
async fn test2_conflicted_merge_stops_and_second_merge_refuses() {
    // The fixture merges itself; abort that merge so the library performs it.
    let fixture = FixtureRepo::conflicted_merge();
    let _ = fixture.git(&["merge", "--abort"]);
    ident(&fixture);
    let repo = open(&fixture).await;
    let result =
        repo.merge(&MergeSpec { rev: "other".into(), no_ff: false, squash: false }, None).await.unwrap();
    assert!(!result.completed);
    assert_eq!(result.conflicts, vec!["f.txt".to_string(), "g.txt".to_string()]);
    assert_eq!(repo.operation_state().await.unwrap(), Some(OperationKind::Merge));

    let err =
        repo.merge(&MergeSpec { rev: "other".into(), no_ff: false, squash: false }, None).await.unwrap_err();
    assert!(matches!(err, GitError::Conflict(_)), "{err:?}");
}

#[tokio::test]
async fn test3_continue_merge_refuses_unresolved_then_commits() {
    let fixture = FixtureRepo::conflicted_merge();
    ident(&fixture);
    let repo = open(&fixture).await;
    let head_before = fixture.git(&["rev-parse", "HEAD"]);

    let err = repo.continue_op(OperationKind::Merge, None).await.unwrap_err();
    assert!(matches!(err, GitError::Conflict(_)), "{err:?}");
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head_before);
    assert_eq!(repo.operation_state().await.unwrap(), Some(OperationKind::Merge));

    fixture.write_bytes("f.txt", b"resolved\n");
    fixture.write_bytes("g.txt", b"g resolved\n");
    let _ = fixture.git(&["add", "f.txt", "g.txt"]);
    let result = repo.continue_op(OperationKind::Merge, None).await.unwrap();
    assert!(result.completed);
    let parents = fixture.git(&["rev-list", "--parents", "-n1", "HEAD"]);
    assert_eq!(parents.split_whitespace().count(), 3, "{parents}");
    assert_eq!(repo.operation_state().await.unwrap(), None);
}

#[tokio::test]
async fn test4_abort_merge_restores_and_nothing_in_progress_is_invalid() {
    let fixture = FixtureRepo::conflicted_merge();
    ident(&fixture);
    let repo = open(&fixture).await;
    let head_before = fixture.git(&["rev-parse", "HEAD"]);

    repo.abort(OperationKind::Merge).await.unwrap();
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head_before);
    assert_eq!(fixture.git(&["status", "--porcelain"]), "");
    // Pre-merge bytes of `main` from the ENG-04 fixture.
    assert_eq!(std::fs::read(fixture.root().join("f.txt")).unwrap(), b"line1\nmain2\nline3\nline4\nline5\n");
    assert_eq!(std::fs::read(fixture.root().join("g.txt")).unwrap(), b"g main\n");
    assert_eq!(repo.operation_state().await.unwrap(), None);

    let err = repo.abort(OperationKind::Merge).await.unwrap_err();
    assert!(matches!(err, GitError::InvalidInput(_)), "{err:?}");
}

/// A squash merge that conflicts leaves `SQUASH_MSG` (and `AUTO_MERGE`) but no `MERGE_HEAD`. It must still
/// be visible as a merge in progress, continuable with a commit, and abortable.
#[tokio::test]
async fn test12_squash_conflict_is_visible_continuable_and_abortable() {
    // The fixture merges itself; abort that merge so the library performs the squash.
    let fixture = FixtureRepo::conflicted_merge();
    let _ = fixture.git(&["merge", "--abort"]);
    ident(&fixture);
    let repo = open(&fixture).await;
    let head_before = fixture.git(&["rev-parse", "HEAD"]);
    assert_eq!(repo.operation_state().await.unwrap(), None);

    let result =
        repo.merge(&MergeSpec { rev: "other".into(), no_ff: false, squash: true }, None).await.unwrap();
    assert!(!result.completed);
    assert_eq!(result.conflicts, vec!["f.txt".to_string(), "g.txt".to_string()]);
    assert!(
        fixture.root().join(".git/SQUASH_MSG").exists(),
        "the squash marker is there (and MERGE_HEAD is not)"
    );
    assert!(!fixture.root().join(".git/MERGE_HEAD").exists());
    assert_eq!(repo.operation_state().await.unwrap(), Some(OperationKind::Merge));
    let conflicts = repo.conflicts().await.unwrap();
    assert_eq!(conflicts.operation, Some(OperationKind::Merge));
    assert_eq!(conflicts.files.len(), 2);

    // Continue is refused while unmerged paths remain, then commits the squash once resolved.
    let err = repo.continue_op(OperationKind::Merge, None).await.unwrap_err();
    assert!(matches!(err, GitError::Conflict(_)), "{err:?}");
    fixture.write_bytes("f.txt", b"resolved\n");
    fixture.write_bytes("g.txt", b"g resolved\n");
    let _ = fixture.git(&["add", "f.txt", "g.txt"]);
    let done = repo.continue_op(OperationKind::Merge, None).await.unwrap();
    assert!(done.completed);
    assert_eq!(repo.operation_state().await.unwrap(), None);
    assert_ne!(fixture.git(&["rev-parse", "HEAD"]), head_before);
    let subject = fixture.git(&["log", "-1", "--format=%s"]);
    assert!(subject.contains("Squashed"), "the squash commit landed: {subject}");
    assert_eq!(fixture.git(&["show", "HEAD:f.txt"]), "resolved\n");

    // A second squash conflict aborts cleanly even though `merge --abort` has no MERGE_HEAD to abort.
    let fixture = FixtureRepo::conflicted_merge();
    let _ = fixture.git(&["merge", "--abort"]);
    ident(&fixture);
    let repo = open(&fixture).await;
    let head_before = fixture.git(&["rev-parse", "HEAD"]);
    let result =
        repo.merge(&MergeSpec { rev: "other".into(), no_ff: false, squash: true }, None).await.unwrap();
    assert!(!result.completed);
    repo.abort(OperationKind::Merge).await.unwrap();
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head_before);
    assert_eq!(fixture.git(&["status", "--porcelain"]), "");
    assert_eq!(repo.operation_state().await.unwrap(), None);
    assert!(!fixture.root().join(".git/SQUASH_MSG").exists());
}

/// `main` changes `f.txt` one way; `feature` (two commits) changes it from the base. Rebasing `feature` onto `main`
/// conflicts on its first commit.
fn rebase_fixture() -> FixtureRepo {
    let fixture = FixtureRepo::new();
    ident(&fixture);
    commit(&fixture, "f.txt", "base\n", "base");
    let _ = fixture.git(&["checkout", "-q", "-b", "feature"]);
    commit(&fixture, "f.txt", "feat\n", "feat1");
    commit(&fixture, "f.txt", "feat2\n", "feat2");
    let _ = fixture.git(&["checkout", "-q", "main"]);
    commit(&fixture, "f.txt", "main\n", "main");
    let _ = fixture.git(&["checkout", "-q", "feature"]);
    fixture
}

#[tokio::test]
async fn test5_rebase_stops_continues_and_aborts() {
    let fixture = rebase_fixture();
    let repo = open(&fixture).await;
    let original_tip = fixture.git(&["rev-parse", "HEAD"]);

    let result = repo.rebase("main", None).await.unwrap();
    assert!(!result.completed);
    assert_eq!(result.conflicts, vec!["f.txt".to_string()]);
    assert_eq!(repo.operation_state().await.unwrap(), Some(OperationKind::Rebase));

    // Resolving to text that differs from `feat2`'s base makes the second commit conflict too.
    fixture.write_bytes("f.txt", b"resolved\n");
    let _ = fixture.git(&["add", "f.txt"]);
    let result = repo.continue_op(OperationKind::Rebase, None).await.unwrap();
    assert!(!result.completed, "second commit must stop again");
    assert_eq!(result.conflicts, vec!["f.txt".to_string()]);
    assert_eq!(repo.operation_state().await.unwrap(), Some(OperationKind::Rebase));

    repo.abort(OperationKind::Rebase).await.unwrap();
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), original_tip);
    assert_eq!(repo.operation_state().await.unwrap(), None);

    // Completing path: resolve each stop, continue until git finishes the rebase.
    let fixture = rebase_fixture();
    let repo = open(&fixture).await;
    assert!(!repo.rebase("main", None).await.unwrap().completed);
    fixture.write_bytes("f.txt", b"resolved\n");
    let _ = fixture.git(&["add", "f.txt"]);
    assert!(!repo.continue_op(OperationKind::Rebase, None).await.unwrap().completed);
    fixture.write_bytes("f.txt", b"final\n");
    let _ = fixture.git(&["add", "f.txt"]);
    let done = repo.continue_op(OperationKind::Rebase, None).await.unwrap();
    assert!(done.completed, "{done:?}");
    assert_eq!(repo.operation_state().await.unwrap(), None);
    assert_eq!(fixture.git(&["show", "HEAD:f.txt"]), "final\n");
}

#[tokio::test]
async fn test7_rebase_refuses_dirty_work_tree_with_git_message() {
    let fixture = rebase_fixture();
    let repo = open(&fixture).await;
    let tip = fixture.git(&["rev-parse", "HEAD"]);
    fixture.write_bytes("f.txt", b"dirty\n");
    let err = repo.rebase("main", None).await.unwrap_err();
    match err {
        GitError::Conflict(msg) => assert!(msg.contains("cannot rebase"), "{msg}"),
        other => panic!("expected Conflict, got {other:?}"),
    }
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), tip);
    assert_eq!(repo.operation_state().await.unwrap(), None);
}

#[tokio::test]
async fn test6_bad_revisions_and_failing_hook() {
    let fixture = diverged_fixture();
    let repo = open(&fixture).await;
    let head_before = fixture.git(&["rev-parse", "HEAD"]);
    for bad in ["--abort", "a b"] {
        let err =
            repo.merge(&MergeSpec { rev: bad.into(), no_ff: false, squash: false }, None).await.unwrap_err();
        assert!(matches!(err, GitError::InvalidInput(_)), "{bad}: {err:?}");
        let err = repo.rebase(bad, None).await.unwrap_err();
        assert!(matches!(err, GitError::InvalidInput(_)), "{bad}: {err:?}");
    }
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head_before);
    assert_eq!(repo.operation_state().await.unwrap(), None);

    // A pre-merge-commit hook that fails gives Failed with its output.
    let hook = fixture.root().join(".git/hooks/pre-merge-commit");
    std::fs::write(&hook, "#!/bin/sh\necho HOOK-REFUSED\nexit 1\n").unwrap();
    std::process::Command::new("chmod").arg("+x").arg(&hook).status().unwrap();
    let err =
        repo.merge(&MergeSpec { rev: "feat".into(), no_ff: false, squash: false }, None).await.unwrap_err();
    match err {
        GitError::Failed { stderr, .. } => assert!(stderr.contains("HOOK-REFUSED"), "{stderr}"),
        other => panic!("expected Failed, got {other:?}"),
    }
}

/// Settings author used when the repository has no identity of its own.
fn settings_author() -> GitAuthor {
    GitAuthor { name: "Settings Author".into(), email: "settings@example.invalid".into() }
}

/// Removes the repository-local identity that [`ident`] sets, so only the runner's environment is left.
fn unident(fixture: &FixtureRepo) {
    let _ = fixture.git(&["config", "--unset", "user.name"]);
    let _ = fixture.git(&["config", "--unset", "user.email"]);
}

#[tokio::test]
async fn test8_merge_without_identity_needs_settings_author() {
    let fixture = diverged_fixture();
    unident(&fixture);
    let repo = open(&fixture).await;
    let head_before = fixture.git(&["rev-parse", "HEAD"]);

    let spec = MergeSpec { rev: "feat".into(), no_ff: false, squash: false };
    let err = repo.merge(&spec, None).await.unwrap_err();
    match &err {
        GitError::InvalidInput(msg) => assert_eq!(msg, "Set your name and e-mail in Settings > Git"),
        other => panic!("expected InvalidInput, got {other:?}"),
    }
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head_before);
    assert_eq!(repo.operation_state().await.unwrap(), None);
    assert!(!fixture.root().join(".git/MERGE_HEAD").exists());

    let result = repo.merge(&spec, Some(&settings_author())).await.unwrap();
    assert!(result.completed, "{result:?}");
    assert_eq!(fixture.git(&["log", "-1", "--format=%an%ae"]), "Settings Authorsettings@example.invalid\n");
    assert_eq!(fixture.git(&["rev-list", "--parents", "-n1", "HEAD"]).split_whitespace().count(), 3);
}

#[tokio::test]
async fn test9_continue_merge_without_identity_uses_settings_author() {
    // conflicted_merge sets no local identity, so the repository has none and the runner has no global one.
    let fixture = FixtureRepo::conflicted_merge();
    let repo = open(&fixture).await;
    let head_before = fixture.git(&["rev-parse", "HEAD"]);

    fixture.write_bytes("f.txt", b"resolved\n");
    fixture.write_bytes("g.txt", b"g resolved\n");
    let _ = fixture.git(&["add", "f.txt", "g.txt"]);
    let err = repo.continue_op(OperationKind::Merge, None).await.unwrap_err();
    assert!(matches!(err, GitError::InvalidInput(ref m) if m.contains("Settings > Git")), "{err:?}");
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head_before);
    assert_eq!(repo.operation_state().await.unwrap(), Some(OperationKind::Merge));

    let result = repo.continue_op(OperationKind::Merge, Some(&settings_author())).await.unwrap();
    assert!(result.completed, "{result:?}");
    assert_eq!(fixture.git(&["log", "-1", "--format=%an%ae"]), "Settings Authorsettings@example.invalid\n");
    assert_eq!(repo.operation_state().await.unwrap(), None);
}

#[tokio::test]
async fn test10_rebase_without_identity_uses_settings_author() {
    let fixture = rebase_fixture();
    unident(&fixture);
    let repo = open(&fixture).await;
    let tip = fixture.git(&["rev-parse", "HEAD"]);

    let err = repo.rebase("main", None).await.unwrap_err();
    assert!(matches!(err, GitError::InvalidInput(ref m) if m.contains("Settings > Git")), "{err:?}");
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), tip);
    assert_eq!(repo.operation_state().await.unwrap(), None);

    let stopped = repo.rebase("main", Some(&settings_author())).await.unwrap();
    assert!(!stopped.completed);
    assert_eq!(repo.operation_state().await.unwrap(), Some(OperationKind::Rebase));

    fixture.write_bytes("f.txt", b"resolved\n");
    let _ = fixture.git(&["add", "f.txt"]);
    assert!(!repo.continue_op(OperationKind::Rebase, Some(&settings_author())).await.unwrap().completed);
    fixture.write_bytes("f.txt", b"final\n");
    let _ = fixture.git(&["add", "f.txt"]);
    let done = repo.continue_op(OperationKind::Rebase, Some(&settings_author())).await.unwrap();
    assert!(done.completed, "{done:?}");
    // The replayed commit keeps its author; the committer is the identity the rebase ran with.
    assert_eq!(fixture.git(&["log", "-1", "--format=%cn%ce"]), "Settings Authorsettings@example.invalid\n");
    assert_eq!(repo.operation_state().await.unwrap(), None);
}

#[tokio::test]
async fn test11_repository_identity_beats_settings_author() {
    let fixture = diverged_fixture();
    ident(&fixture);
    let repo = open(&fixture).await;

    let spec = MergeSpec { rev: "feat".into(), no_ff: false, squash: false };
    let result = repo.merge(&spec, Some(&settings_author())).await.unwrap();
    assert!(result.completed, "{result:?}");
    assert_eq!(fixture.git(&["log", "-1", "--format=%an%ae"]), "Tt@example.invalid\n");
}
