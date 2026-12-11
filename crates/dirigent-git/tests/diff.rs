//! Acceptance tests of GIT7: diffs and blobs. The git CLI of the host is the oracle.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::sync::Arc;

use dirigent_git::diff::DiffQuery;
use dirigent_git::repo::Repo;
use dirigent_git::testkit::FixtureRepo;
use dirigent_git::{GitConfig, GitError, GitRunner};
use dirigent_types::diff::{FileStatus, LineKind};
use dirigent_types::git::{BlobRev, DiffScope};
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

/// Oracle lines `added<TAB>deleted<TAB>path` from `git diff --numstat -M <args>`.
fn oracle_numstat(fixture: &FixtureRepo, args: &[&str]) -> Vec<String> {
    let mut full = vec!["diff", "--numstat", "-M"];
    full.extend_from_slice(args);
    let mut lines: Vec<String> = fixture.git(&full).lines().map(str::to_string).collect();
    lines.sort();
    lines
}

/// Our entries as the same numstat lines (binary files print `-`).
fn ours_numstat(files: &[dirigent_types::diff::DiffFileEntry]) -> Vec<String> {
    let mut lines: Vec<String> = files
        .iter()
        .map(|f| {
            if f.binary {
                format!("-\t-\t{}", f.path)
            } else {
                format!("{}\t{}\t{}", f.additions, f.deletions, f.path)
            }
        })
        .collect();
    lines.sort();
    lines
}

/// A fixture with eight kinds of change: modified, staged modification, staged add, untracked add, deleted, staged
/// delete, binary change, and an unchanged file. Returns the fixture.
fn eight_change_fixture() -> FixtureRepo {
    let fixture = FixtureRepo::new();
    commit(&fixture, "keep.txt", "same\n", "base");
    commit(&fixture, "mod.txt", "one\ntwo\n", "mod base");
    commit(&fixture, "staged.txt", "x\n", "staged base");
    commit(&fixture, "del.txt", "gone\n", "del base");
    commit(&fixture, "sdel.txt", "gone too\n", "sdel base");
    commit(&fixture, "bin.dat", "a\n", "bin base");
    // Unstaged modification.
    fixture.write_bytes("mod.txt", b"one\ntwo\nthree\n");
    // Staged modification.
    fixture.write_bytes("staged.txt", b"x\ny\n");
    let _ = fixture.git(&["add", "staged.txt"]);
    // Staged new file.
    fixture.write_bytes("new_staged.txt", b"n1\nn2\n");
    let _ = fixture.git(&["add", "new_staged.txt"]);
    // Untracked new file.
    fixture.write_bytes("untracked.txt", b"u1\n");
    // Unstaged deletion.
    let _ = std::fs::remove_file(fixture.root().join("del.txt"));
    // Staged deletion.
    let _ = fixture.git(&["rm", "-q", "sdel.txt"]);
    // Binary change in the work tree.
    fixture.write_bytes("bin.dat", b"\0\x01\x02\x03");
    fixture
}

#[tokio::test]
async fn test1_worktree_and_staged_match_git_oracle() {
    let fixture = eight_change_fixture();
    let repo = open(&fixture).await;

    // WorkTree: tracked changes from `git diff --numstat`, plus the untracked file (git lists it under --others).
    let work = repo.diff_files(&DiffScope::WorkTree, &DiffQuery::default()).await.unwrap();
    let ours = ours_numstat(&work.files);
    let mut oracle = oracle_numstat(&fixture, &[]);
    oracle.push("1\t0\tuntracked.txt".to_string());
    oracle.sort();
    assert_eq!(ours, oracle);
    let untracked = work.files.iter().find(|f| f.path == "untracked.txt").unwrap();
    assert_eq!(untracked.status, FileStatus::Added);
    assert!(work.files.iter().find(|f| f.path == "bin.dat").unwrap().binary);
    assert_eq!(work.files.iter().find(|f| f.path == "del.txt").unwrap().status, FileStatus::Deleted);

    // Staged: after `git add -A` the index diff must equal `git diff --cached --numstat`.
    let _ = fixture.git(&["add", "-A"]);
    let staged = repo.diff_files(&DiffScope::Staged, &DiffQuery::default()).await.unwrap();
    assert_eq!(ours_numstat(&staged.files), oracle_numstat(&fixture, &["--cached"]));
    assert_eq!(staged.files.iter().find(|f| f.path == "sdel.txt").unwrap().status, FileStatus::Deleted);
    assert_eq!(staged.files.iter().find(|f| f.path == "new_staged.txt").unwrap().status, FileStatus::Added);
}

#[tokio::test]
async fn test2_file_patch_rebuilds_worktree_file_and_token_is_sha256_of_git_output() {
    let fixture = FixtureRepo::new();
    commit(&fixture, "f.txt", "a\nb\nc\nd\ne\nf\ng\n", "base");
    fixture.write_bytes("f.txt", b"a\nB\nc\nd\ne\nF\ng\nh\n");
    let repo = open(&fixture).await;

    let file = repo
        .diff_file(&DiffScope::WorkTree, "f.txt", &DiffQuery { context: 3, ignore_whitespace: false })
        .await
        .unwrap();
    // Rebuild the new side from the old text and the hunks: old lines are context and removed, new are context and added.
    let old: Vec<&str> = "a\nb\nc\nd\ne\nf\ng\n".lines().collect();
    let mut rebuilt: Vec<String> = Vec::new();
    let mut cursor = 0usize;
    for hunk in &file.hunks {
        // With no old lines, `old_start` names the line after which the insertion happens (unified diff rule).
        let start = if hunk.old_lines == 0 {
            hunk.old_start as usize
        } else {
            hunk.old_start.saturating_sub(1) as usize
        };
        rebuilt.extend(old[cursor..start].iter().copied().map(str::to_string));
        for line in &hunk.lines {
            match line.kind {
                LineKind::Context | LineKind::Added => rebuilt.push(line.text.clone()),
                LineKind::Removed => {}
            }
        }
        cursor = start + hunk.old_lines as usize;
    }
    rebuilt.extend(old[cursor..].iter().copied().map(str::to_string));
    let new_text = std::fs::read_to_string(fixture.root().join("f.txt")).unwrap();
    assert_eq!(rebuilt.join("\n") + "\n", new_text);

    // The token is the SHA-256 of the raw `git diff` output of the file (the oracle is the git CLI itself).
    let raw =
        fixture.git(&["diff", "-M", "--no-color", "--no-ext-diff", "--no-textconv", "-U3", "--", "f.txt"]);
    assert_eq!(file.token, sha256_hex(raw.as_bytes()));
    assert!(!file.truncated);
}

#[tokio::test]
async fn test3_unborn_root_and_merge_commits() {
    // Unborn: staged files are listed; Head falls back to Staged.
    let unborn = FixtureRepo::new();
    unborn.write_bytes("x.txt", b"x\n");
    unborn.write_bytes("y.txt", b"y\n");
    let _ = unborn.git(&["add", "-A"]);
    let repo = open(&unborn).await;
    let staged = repo.diff_files(&DiffScope::Staged, &DiffQuery::default()).await.unwrap();
    let head = repo.diff_files(&DiffScope::Head, &DiffQuery::default()).await.unwrap();
    assert_eq!(staged.files.len(), 2);
    assert!(staged.files.iter().all(|f| f.status == FileStatus::Added));
    assert_eq!(head, staged);

    // Root commit: every file is Added, and the oracle is the root's `--numstat` against the empty tree.
    let root = FixtureRepo::new();
    commit(&root, "a.txt", "1\n2\n", "root");
    commit(&root, "b.txt", "3\n", "second");
    let root_sha = root.git(&["rev-list", "--max-parents=0", "HEAD"]).trim().to_string();
    let repo = open(&root).await;
    let listing =
        repo.diff_files(&DiffScope::Commit { rev: root_sha.clone() }, &DiffQuery::default()).await.unwrap();
    assert_eq!(listing.files.len(), 1);
    assert_eq!(listing.files[0].path, "a.txt");
    assert_eq!(listing.files[0].status, FileStatus::Added);
    assert_eq!(listing.files[0].additions, 2);

    // Merge commit: first-parent diff equals `git diff rev^1 rev --numstat`.
    let merged = FixtureRepo::new();
    commit(&merged, "base.txt", "b\n", "base");
    let _ = merged.git(&["checkout", "-q", "-b", "side"]);
    commit(&merged, "side.txt", "s\n", "side");
    let _ = merged.git(&["checkout", "-q", "main"]);
    commit(&merged, "main.txt", "m\n", "main");
    let _ = merged.git(&["merge", "-q", "--no-edit", "side"]);
    let merge_sha = merged.git(&["rev-parse", "HEAD"]).trim().to_string();
    let repo = open(&merged).await;
    let listing =
        repo.diff_files(&DiffScope::Commit { rev: merge_sha.clone() }, &DiffQuery::default()).await.unwrap();
    let ours = ours_numstat(&listing.files);
    let mut oracle: Vec<String> = merged
        .git(&["diff", "--numstat", "-M", &format!("{merge_sha}^1"), &merge_sha])
        .lines()
        .map(str::to_string)
        .collect();
    oracle.sort();
    assert_eq!(ours, oracle);
}

#[tokio::test]
async fn test4_range_and_stash_with_untracked() {
    let fixture = FixtureRepo::new();
    commit(&fixture, "a.txt", "1\n", "one");
    commit(&fixture, "a.txt", "2\n", "two");
    commit(&fixture, "b.txt", "3\n", "three");
    let repo = open(&fixture).await;
    let range = repo
        .diff_files(&DiffScope::Range { from: "HEAD~2".into(), to: "HEAD".into() }, &DiffQuery::default())
        .await
        .unwrap();
    assert_eq!(ours_numstat(&range.files), oracle_numstat(&fixture, &["HEAD~2", "HEAD"]));

    // Stash with a tracked modification and an untracked file.
    fixture.write_bytes("a.txt", b"changed\n");
    fixture.write_bytes("u.txt", b"untracked\n");
    let _ = fixture.git(&["stash", "push", "-u", "-q"]);
    let stash = repo.diff_files(&DiffScope::Stash { index: 0 }, &DiffQuery::default()).await.unwrap();
    let oracle: Vec<String> = fixture
        .git(&["stash", "show", "--include-untracked", "--numstat", "stash@{0}"])
        .lines()
        .map(str::to_string)
        .collect::<Vec<_>>();
    let mut oracle = oracle;
    oracle.sort();
    assert_eq!(ours_numstat(&stash.files), oracle);
    assert!(stash.files.iter().any(|f| f.path == "u.txt" && f.status == FileStatus::Added));
}

/// Lower-case hex SHA-256, computed by the test independently of the crate.
fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().fold(String::new(), |mut out, b| {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
        out
    })
}

#[tokio::test]
async fn test5_ignore_whitespace_hides_whitespace_only_change() {
    let fixture = FixtureRepo::new();
    commit(&fixture, "w.txt", "alpha\nbeta\n", "base");
    fixture.write_bytes("w.txt", b"alpha  \nbeta\n");
    let repo = open(&fixture).await;
    let shown = repo.diff_files(&DiffScope::WorkTree, &DiffQuery::default()).await.unwrap();
    assert_eq!(shown.files.len(), 1);
    let hidden = repo
        .diff_files(&DiffScope::WorkTree, &DiffQuery { context: 3, ignore_whitespace: true })
        .await
        .unwrap();
    let oracle = fixture.git(&["diff", "-w", "--numstat", "--"]);
    assert_eq!(oracle.trim(), "");
    assert_eq!(hidden.files.len(), 0);
    let file = repo.diff_file(&DiffScope::WorkTree, "w.txt", &DiffQuery::default()).await.unwrap();
    assert_eq!(file.additions, 1);
}

#[tokio::test]
async fn test6_limits_cap_lines_and_files() {
    let fixture = FixtureRepo::new();
    let big: String = (0..60_000).fold(String::new(), |mut out, i| {
        use std::fmt::Write as _;
        let _ = writeln!(out, "line {i}");
        out
    });
    commit(&fixture, "big.txt", "", "empty");
    fixture.write_bytes("big.txt", big.as_bytes());
    let repo = open(&fixture).await;
    let file = repo.diff_file(&DiffScope::WorkTree, "big.txt", &DiffQuery::default()).await.unwrap();
    assert!(file.truncated);
    let lines: usize = file.hunks.iter().map(|h| h.lines.len()).sum();
    assert!(lines <= 50_000, "got {lines} lines");

    let many = FixtureRepo::new();
    commit(&many, "seed.txt", "s\n", "seed");
    for i in 0..6_000 {
        many.write_bytes(&format!("d/f{i:05}.txt"), b"x\n");
    }
    let repo = open(&many).await;
    let listing = repo.diff_files(&DiffScope::WorkTree, &DiffQuery::default()).await.unwrap();
    assert_eq!(listing.files.len(), 5_000);
    assert!(listing.truncated);
}

#[tokio::test]
async fn test7_blob_text_image_binary_size_and_symlink() {
    // PNG magic + 1x1 image: the 67-byte fixture written by the test.
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00,
        0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00,
        0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0, 0x1F, 0x00, 0x05,
        0x05, 0x02, 0x00, 0x5F, 0x2B, 0x40, 0x9D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42,
        0x60, 0x82,
    ];
    let fixture = FixtureRepo::new();
    commit(&fixture, "t.txt", "hello\n", "text");
    commit(&fixture, "img.png", "placeholder\n", "img");
    fixture.write_bytes("img.png", PNG);
    commit(&fixture, "nul.bin", "x\n", "nul");
    fixture.write_bytes("nul.bin", b"ab\0cd");
    fixture.write_bytes("big.bin", &vec![b'a'; 9 * 1024 * 1024]);
    let repo = open(&fixture).await;
    let max = 8 * 1024 * 1024;

    let text = repo.blob(&BlobRev::WorkTree, "t.txt", max).await.unwrap();
    assert_eq!(text.text.as_deref(), Some("hello\n"));
    assert!(!text.binary);

    let img = repo.blob(&BlobRev::WorkTree, "img.png", max).await.unwrap();
    assert_eq!(img.mime.as_deref(), Some("image/png"));
    assert!(img.image_base64.is_some());
    assert!(img.text.is_none());

    let nul = repo.blob(&BlobRev::WorkTree, "nul.bin", max).await.unwrap();
    assert!(nul.binary);
    assert!(nul.text.is_none());

    let big = repo.blob(&BlobRev::WorkTree, "big.bin", max).await.unwrap();
    assert!(big.binary);
    assert_eq!(big.size, 9 * 1024 * 1024);

    // Index and HEAD versions read through git show.
    let head = repo.blob(&BlobRev::Head, "t.txt", max).await.unwrap();
    assert_eq!(head.text.as_deref(), Some("hello\n"));

    // Symlink in the work tree is refused.
    std::os::unix::fs::symlink(fixture.root().join("t.txt"), fixture.root().join("link")).unwrap();
    let _ = fixture.git(&["add", "link"]);
    let err = repo.blob(&BlobRev::WorkTree, "link", max).await.unwrap_err();
    assert!(matches!(err, GitError::InvalidInput(_)));

    // Stage outside 1..=3 is refused.
    let err = repo.blob(&BlobRev::Stage { stage: 4 }, "t.txt", max).await.unwrap_err();
    assert!(matches!(err, GitError::InvalidInput(_)));
}

#[tokio::test]
async fn test7c_blob_worktree_refuses_intermediate_symlink_escape() {
    let fixture = FixtureRepo::new();
    commit(&fixture, "sub/real.txt", "inside\n", "inside");
    let repo = open(&fixture).await;
    let max = 8 * 1024 * 1024;
    // Control: a regular file below a real directory inside the root reads fine.
    let inside = repo.blob(&BlobRev::WorkTree, "sub/real.txt", max).await.unwrap();
    assert_eq!(inside.text.as_deref(), Some("inside\n"));

    // A directory symlink inside the repository pointing outside it must not make the outside file
    // readable through a work-tree blob path: the canonical target leaves the root.
    let outside = TempDir::new().unwrap();
    std::fs::write(outside.path().join("secret.txt"), b"secret\n").unwrap();
    std::os::unix::fs::symlink(outside.path(), fixture.root().join("linkdir")).unwrap();
    let err = repo.blob(&BlobRev::WorkTree, "linkdir/secret.txt", max).await.unwrap_err();
    assert!(matches!(err, GitError::InvalidInput(_)), "got {err:?}");
}

#[tokio::test]
async fn test8_injection_values_do_not_create_files_or_change_output() {
    let fixture = FixtureRepo::new();
    commit(&fixture, "a.txt", "1\n", "one");
    fixture.write_bytes("a.txt", b"2\n");
    let repo = open(&fixture).await;
    let before = repo.diff_files(&DiffScope::WorkTree, &DiffQuery::default()).await.unwrap();

    let out_path = fixture.root().join("x");
    let evil = repo.diff_file(&DiffScope::WorkTree, "--output=/tmp/x", &DiffQuery::default()).await;
    assert!(matches!(evil, Err(GitError::InvalidInput(_))));
    let rev = repo
        .diff_files(&DiffScope::Range { from: "--stat".into(), to: "HEAD".into() }, &DiffQuery::default())
        .await;
    assert!(rev.is_err());
    assert!(!out_path.exists());
    // /tmp/x may exist on a shared host; the call must not change it.
    let tmp_before = std::fs::metadata("/tmp/x").map(|m| m.len()).ok();
    let _ = repo.diff_file(&DiffScope::WorkTree, "--output=/tmp/x", &DiffQuery::default()).await;
    assert_eq!(std::fs::metadata("/tmp/x").map(|m| m.len()).ok(), tmp_before);

    let after = repo.diff_files(&DiffScope::WorkTree, &DiffQuery::default()).await.unwrap();
    assert_eq!(before, after);
}

#[tokio::test]
async fn test9_repository_external_diff_is_not_run() {
    let fixture = FixtureRepo::new();
    commit(&fixture, "e.txt", "a\n", "base");
    fixture.write_bytes("e.txt", b"b\n");
    let marker = std::env::temp_dir().join("p2git-marker-GIT7");
    let _ = std::fs::remove_file(&marker);
    let _ = fixture.git(&["config", "diff.external", &format!("touch {}", marker.display())]);
    let repo = open(&fixture).await;
    let file = repo.diff_file(&DiffScope::WorkTree, "e.txt", &DiffQuery::default()).await.unwrap();
    assert_eq!(file.additions, 1);
    assert!(!marker.exists(), "external diff program ran");
}

#[tokio::test]
async fn test7b_text_over_two_mib_is_binary() {
    let fixture = FixtureRepo::new();
    // Valid UTF-8 without NUL, 2 MiB + 1 byte: over the text cap, under the 8 MiB blob cap.
    fixture.write_bytes("long.txt", &vec![b'a'; 2 * 1024 * 1024 + 1]);
    let repo = open(&fixture).await;
    let blob = repo.blob(&BlobRev::WorkTree, "long.txt", 8 * 1024 * 1024).await.unwrap();
    assert!(blob.binary);
    assert!(blob.text.is_none());
    assert_eq!(blob.size, 2 * 1024 * 1024 + 1);
}
