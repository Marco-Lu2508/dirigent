//! Acceptance tests of GIT14: conflict listing, the three-way model of one file and resolution.
//! The git CLI of the host is the oracle; expected states are read back with git, never through the code under test.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;

use dirigent_diff::compose::compose;
use dirigent_git::repo::Repo;
use dirigent_git::testkit::FixtureRepo;
use dirigent_git::{GitConfig, GitError, GitRunner};
use dirigent_types::git::OperationKind;
use dirigent_types::merge::{ChunkChoice, ChunkKind, ConflictKind, ConflictSide, WholeFileReason};
use tempfile::TempDir;

/// A runner whose git home is a fresh temporary directory that outlives the test.
fn live_runner() -> Arc<GitRunner> {
    let home = TempDir::new().unwrap().keep().join("home");
    GitRunner::new(GitConfig { home, ..GitConfig::default() })
}

/// Opens the fixture as a [`Repo`].
async fn open(fx: &FixtureRepo) -> Repo {
    Repo::open(&live_runner(), fx.root()).await.unwrap()
}

/// Repository-local identity, so library commits work with the runner's cleared environment.
fn ident(fx: &FixtureRepo) {
    let _ = fx.git(&["config", "user.name", "T"]);
    let _ = fx.git(&["config", "user.email", "t@example.invalid"]);
}

/// The ENG-04 fixture with its identity set.
fn conflicted() -> FixtureRepo {
    let fx = FixtureRepo::conflicted_merge();
    ident(&fx);
    fx
}

/// Runs `git <args>` in `root` with no user configuration, optional stdin; returns the exit code and stdout.
/// Used where a non-zero exit is part of the scenario, which the fixture's `git` helper would turn into a panic.
fn run(root: &Path, args: &[&str], stdin: Option<&[u8]>) -> (Option<i32>, Vec<u8>) {
    let mut child = Command::new("git")
        .current_dir(root)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", root)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "T")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "T")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .env("LC_ALL", "C")
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn git");
    let mut pipe = child.stdin.take().expect("stdin");
    if let Some(bytes) = stdin {
        pipe.write_all(bytes).expect("write stdin");
    }
    drop(pipe);
    let out = child.wait_with_output().expect("wait git");
    (out.status.code(), out.stdout)
}

/// Tree object id of `HEAD` in the fixture.
fn tree_of(fx: &FixtureRepo, rev: &str) -> String {
    fx.git(&["rev-parse", &format!("{rev}^{{tree}}")]).trim().to_string()
}

/// Builds a merge conflict on `file`: `base` on main, `theirs` on branch `other`, `ours` on main; then merges `other`.
fn conflict_on(file: &str, base: &[u8], ours: &[u8], theirs: &[u8]) -> FixtureRepo {
    let fx = FixtureRepo::new();
    ident(&fx);
    fx.write_bytes(file, base);
    let _ = fx.git(&["add", "-A"]);
    let _ = fx.git(&["commit", "-q", "-m", "base"]);
    let _ = fx.git(&["checkout", "-q", "-b", "other"]);
    fx.write_bytes(file, theirs);
    let _ = fx.git(&["commit", "-q", "-am", "other"]);
    let _ = fx.git(&["checkout", "-q", "main"]);
    fx.write_bytes(file, ours);
    let _ = fx.git(&["commit", "-q", "-am", "main"]);
    let (code, _) = run(fx.root(), &["merge", "-q", "--no-edit", "other"], None);
    assert_eq!(code, Some(1), "the merge must stop on a conflict");
    fx
}

#[tokio::test]
async fn test1_conflicts_lists_kinds_and_operation() {
    let fx = conflicted();
    let list = open(&fx).await.conflicts().await.unwrap();
    assert_eq!(list.operation, Some(OperationKind::Merge));
    let kind = |p: &str| list.files.iter().find(|f| f.path == p).map(|f| f.kind);
    assert_eq!(kind("f.txt"), Some(ConflictKind::BothModified));
    assert_eq!(kind("g.txt"), Some(ConflictKind::DeletedByThem));
    assert_eq!(kind("h.txt"), None, "a clean merge is not a conflict");
    assert_eq!(list.files.len(), 2);
}

#[tokio::test]
async fn test2_model_of_f_compose_matches_stage_two_and_token_moves() {
    let fx = conflicted();
    let repo = open(&fx).await;
    let model = repo.conflict_model("f.txt").await.unwrap();
    assert_eq!(model.whole_file_only, None);
    assert_eq!(model.kind, ConflictKind::BothModified);
    assert_eq!(model.ours_label, "main");
    assert_eq!(model.theirs_label, "other");
    assert_eq!(model.base_label, "base");
    let m = model.model.clone().expect("a chunk model");
    let conflicts: Vec<_> = m.chunks.iter().filter(|c| c.kind == ChunkKind::Conflict).collect();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].ours, vec!["main2\n".to_string()]);
    assert_eq!(conflicts[0].theirs, vec!["other2\n".to_string()]);
    assert!(m.chunks.iter().any(|c| c.kind == ChunkKind::Stable));
    let choices: Vec<ChunkChoice> = m
        .chunks
        .iter()
        .map(|c| if c.kind == ChunkKind::Conflict { ChunkChoice::Ours } else { ChunkChoice::Auto })
        .collect();
    assert_eq!(compose(&m, &choices).text, fx.git(&["show", ":2:f.txt"]));

    // The token is stable across calls and changes when a stage changes.
    assert_eq!(repo.conflict_model("f.txt").await.unwrap().token, model.token);
    let (_, blob) = run(fx.root(), &["hash-object", "-w", "--stdin"], Some(b"changed stage two\n"));
    let oid = String::from_utf8_lossy(&blob).trim().to_string();
    let entry = format!("100644 {oid} 2\tf.txt\n");
    let (code, _) = run(fx.root(), &["update-index", "--index-info"], Some(entry.as_bytes()));
    assert_eq!(code, Some(0));
    assert_ne!(repo.conflict_model("f.txt").await.unwrap().token, model.token);
}

#[tokio::test]
async fn test3_whole_file_reasons() {
    let fx = conflicted();
    let repo = open(&fx).await;
    let g = repo.conflict_model("g.txt").await.unwrap();
    assert_eq!(g.whole_file_only, Some(WholeFileReason::DeleteConflict));
    assert!(g.model.is_none());

    let bin = conflict_on("b.bin", b"x\0\n", b"a\0\n", b"c\0\n");
    let m = open(&bin).await.conflict_model("b.bin").await.unwrap();
    assert_eq!(m.whole_file_only, Some(WholeFileReason::Binary));
    assert!(m.model.is_none());

    let big = vec![b'a'; 21 * 1024 * 1024];
    let large = conflict_on("big.txt", b"x\n", &big, b"y\n");
    let m = open(&large).await.conflict_model("big.txt").await.unwrap();
    assert_eq!(m.whole_file_only, Some(WholeFileReason::TooLarge));
    assert!(m.model.is_none());
}

#[tokio::test]
async fn test4_resolve_stages_and_rejects_bad_input() {
    let fx = conflicted();
    let repo = open(&fx).await;
    let model = repo.conflict_model("f.txt").await.unwrap();
    let text = "line1\nresolved\nline3\nline4\nline5\n";

    let wrong = "0".repeat(64);
    let err = repo.resolve("f.txt", text, &wrong).await.unwrap_err();
    assert!(matches!(err, GitError::Conflict(_)), "{err:?}");
    assert_ne!(fx.git(&["ls-files", "-u", "f.txt"]), "");
    assert!(std::fs::read_to_string(fx.root().join("f.txt")).unwrap().contains("main2"));

    let err = repo.resolve("f.txt", "a\0b\n", &model.token).await.unwrap_err();
    assert!(matches!(err, GitError::InvalidInput(_)), "{err:?}");

    repo.resolve("f.txt", text, &model.token).await.unwrap();
    assert_eq!(fx.git(&["ls-files", "-u", "f.txt"]), "");
    assert_eq!(std::fs::read_to_string(fx.root().join("f.txt")).unwrap(), text);
    let staged = fx.git(&["diff", "--cached", "--", "f.txt"]);
    assert!(staged.contains("+resolved"), "{staged}");
}

#[tokio::test]
async fn test5_symlink_target_is_refused_and_not_followed() {
    let fx = conflicted();
    let repo = open(&fx).await;
    let model = repo.conflict_model("f.txt").await.unwrap();
    let outside = TempDir::new().unwrap();
    let target = outside.path().join("target.txt");
    std::fs::write(&target, "keep\n").unwrap();
    let f = fx.root().join("f.txt");
    std::fs::remove_file(&f).unwrap();
    std::os::unix::fs::symlink(&target, &f).unwrap();

    let err = repo.resolve("f.txt", "new\n", &model.token).await.unwrap_err();
    assert!(matches!(err, GitError::InvalidInput(_)), "{err:?}");
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep\n");
    assert!(std::fs::symlink_metadata(&f).unwrap().file_type().is_symlink());
}

/// An intermediate directory symlink pointing outside the repository must not let the conflict model read
/// the outside file as the work-tree version: the canonical target leaves the root and is refused.
#[tokio::test]
async fn test5b_conflict_model_refuses_intermediate_symlink_escape() {
    let fx = FixtureRepo::new();
    ident(&fx);
    fx.write_bytes("dir/f.txt", b"base\n");
    let _ = fx.git(&["add", "-A"]);
    let _ = fx.git(&["commit", "-q", "-m", "base"]);
    let _ = fx.git(&["checkout", "-q", "-b", "other"]);
    fx.write_bytes("dir/f.txt", b"other\n");
    let _ = fx.git(&["commit", "-q", "-a", "-m", "other"]);
    let _ = fx.git(&["checkout", "-q", "main"]);
    fx.write_bytes("dir/f.txt", b"main\n");
    let _ = fx.git(&["commit", "-q", "-a", "-m", "main"]);
    let (code, _) = run(fx.root(), &["merge", "--no-edit", "other"], None);
    assert_eq!(code, Some(1), "the merge stops on a conflict");

    let repo = open(&fx).await;
    let control = repo.conflict_model("dir/f.txt").await.unwrap();
    assert_eq!(control.kind, ConflictKind::BothModified);

    let outside = TempDir::new().unwrap();
    std::fs::create_dir(outside.path().join("dir")).unwrap();
    std::fs::write(outside.path().join("dir/f.txt"), b"outside\n").unwrap();
    std::fs::remove_dir_all(fx.root().join("dir")).unwrap();
    std::os::unix::fs::symlink(outside.path().join("dir"), fx.root().join("dir")).unwrap();

    let err = repo.conflict_model("dir/f.txt").await.unwrap_err();
    assert!(matches!(err, GitError::InvalidInput(_)), "got {err:?}");
}

#[tokio::test]
async fn test6_continue_after_resolving_matches_cli_twin() {
    let fx = conflicted();
    let twin = fx.twin();
    let f_text = "line1\nresolved\nline3\nline4\nline5\n";
    std::fs::write(twin.root().join("f.txt"), f_text).unwrap();
    let _ = twin.git(&["add", "--", "f.txt"]);
    let _ = twin.git(&["rm", "-q", "--", "g.txt"]);
    let _ = twin.git(&["commit", "-q", "--no-edit"]);

    let repo = open(&fx).await;
    let model = repo.conflict_model("f.txt").await.unwrap();
    repo.resolve("f.txt", f_text, &model.token).await.unwrap();
    repo.resolve_side("g.txt", ConflictSide::Delete).await.unwrap();
    let done = repo.continue_op(OperationKind::Merge, None).await.unwrap();
    assert!(done.completed);
    assert_eq!(tree_of(&fx, "HEAD"), tree_of(&twin, "HEAD"));
    assert_eq!(repo.operation_state().await.unwrap(), None);
}

#[tokio::test]
async fn test7_resolve_side_equals_checkout_and_rm() {
    // Theirs on f.txt equals `git checkout --theirs` plus `git add` on the twin.
    let fx = conflicted();
    let twin = fx.twin();
    let _ = twin.git(&["checkout", "--theirs", "--", "f.txt"]);
    let _ = twin.git(&["add", "--", "f.txt"]);
    open(&fx).await.resolve_side("f.txt", ConflictSide::Theirs).await.unwrap();
    assert_eq!(fx.git(&["show", ":0:f.txt"]), twin.git(&["show", ":0:f.txt"]));
    assert_eq!(fx.git(&["show", ":0:f.txt"]), "line1\nother2\nline3\nline4\nline5\n");
    assert_eq!(fx.git(&["ls-files", "-u", "f.txt"]), "");

    // Ours on g.txt keeps our version; they deleted it, we kept it.
    let fx = conflicted();
    let twin = fx.twin();
    let _ = twin.git(&["checkout", "--ours", "--", "g.txt"]);
    let _ = twin.git(&["add", "--", "g.txt"]);
    open(&fx).await.resolve_side("g.txt", ConflictSide::Ours).await.unwrap();
    assert_eq!(fx.git(&["show", ":0:g.txt"]), twin.git(&["show", ":0:g.txt"]));
    assert_eq!(fx.git(&["show", ":0:g.txt"]), "g main\n");

    // Theirs on g.txt removes it; Delete on f.txt removes it. Both equal `git rm` on the twin.
    let fx = conflicted();
    let twin = fx.twin();
    let _ = twin.git(&["rm", "-q", "--", "g.txt"]);
    open(&fx).await.resolve_side("g.txt", ConflictSide::Theirs).await.unwrap();
    assert!(!fx.root().join("g.txt").exists());
    assert_eq!(fx.git(&["ls-files", "g.txt"]), twin.git(&["ls-files", "g.txt"]));
    assert_eq!(fx.git(&["ls-files", "-u", "g.txt"]), "");

    let fx = conflicted();
    let twin = fx.twin();
    let _ = twin.git(&["rm", "-q", "--", "f.txt"]);
    open(&fx).await.resolve_side("f.txt", ConflictSide::Delete).await.unwrap();
    assert!(!fx.root().join("f.txt").exists());
    assert_eq!(fx.git(&["ls-files", "f.txt"]), twin.git(&["ls-files", "f.txt"]));
}

#[tokio::test]
async fn test8_rebase_labels_are_swapped() {
    let fx = FixtureRepo::new();
    ident(&fx);
    fx.write_bytes("f.txt", b"one\ntwo\nthree\n");
    let _ = fx.git(&["add", "-A"]);
    let _ = fx.git(&["commit", "-q", "-m", "base"]);
    let _ = fx.git(&["checkout", "-q", "-b", "feat"]);
    fx.write_bytes("f.txt", b"one\nfeat\nthree\n");
    let _ = fx.git(&["commit", "-q", "-am", "feat"]);
    let _ = fx.git(&["checkout", "-q", "main"]);
    fx.write_bytes("f.txt", b"one\nmain\nthree\n");
    let _ = fx.git(&["commit", "-q", "-am", "main"]);
    let _ = fx.git(&["checkout", "-q", "feat"]);
    let (code, _) = run(fx.root(), &["rebase", "main"], None);
    assert_eq!(code, Some(1), "the rebase must stop on a conflict");

    let model = open(&fx).await.conflict_model("f.txt").await.unwrap();
    assert_eq!(model.ours_label, "main");
    assert_eq!(model.theirs_label, "feat");
    assert_eq!(model.base_label, "base");
    let m = model.model.expect("a chunk model");
    let c = m.chunks.iter().find(|c| c.kind == ChunkKind::Conflict).expect("a conflict chunk");
    assert_eq!(c.ours, vec!["main\n".to_string()]);
    assert_eq!(c.theirs, vec!["feat\n".to_string()]);
    assert!(fx.git(&["show", ":2:f.txt"]).contains("main"));
}
