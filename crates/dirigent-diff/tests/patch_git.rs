//! Round trip against real git: `git diff` output parsed by `parse_patch`, and a hunk staged with `git apply`.

#![allow(clippy::expect_used, reason = "tests report fixture failures with expect messages")]

use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

use dirigent_diff::patch::{PatchLimits, hunk_patch, parse_patch};

/// Runs git in `dir` and returns its stdout; `None` when git is missing (the test then skips).
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(["-c", "core.quotePath=false", "-c", "user.name=test", "-c", "user.email=test@example.invalid"])
        .args(args)
        .current_dir(dir)
        .output()
        .ok()?;
    assert!(output.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).ok()
}

fn require_git() -> bool {
    let present = Command::new("git").arg("--version").output().is_ok_and(|out| out.status.success());
    assert!(present || std::env::var_os("DIRIGENT_REQUIRE_GIT").is_none(), "git is required but missing");
    present
}

fn limits() -> PatchLimits {
    PatchLimits { max_files: 5000, max_lines: 50000 }
}

#[test]
fn staging_one_hunk_with_git_apply() {
    if !require_git() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    git(root, &["init", "-q"]);
    let original: String = (1..=30).fold(String::new(), |mut acc, n| {
        let _ = writeln!(acc, "line {n}");
        acc
    });
    std::fs::write(root.join("f.txt"), &original).expect("write");
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "base"]);
    let edited = original
        .replace("line 2\n", "two\n")
        .replace("line 15\n", "fifteen\n")
        .replace("line 28\n", "twenty-eight\n");
    std::fs::write(root.join("f.txt"), &edited).expect("write");

    let worktree_patch =
        git(root, &["diff", "--no-color", "--no-ext-diff", "--no-textconv", "-M"]).expect("diff");
    let parsed = parse_patch(&worktree_patch, &limits()).expect("parses");
    let file = &parsed.files[0];
    assert_eq!(file.hunks.len(), 3, "three hunks expected");

    let patch = hunk_patch(file, &[1]).expect("builds");
    let mut child = Command::new("git")
        .args(["apply", "--cached", "--recount", "-"])
        .current_dir(root)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn git apply");
    {
        use std::io::Write as _;
        let stdin = child.stdin.as_mut().expect("stdin");
        stdin.write_all(patch.as_bytes()).expect("write patch");
    }
    let output = child.wait_with_output().expect("wait");
    assert!(output.status.success(), "git apply: {}", String::from_utf8_lossy(&output.stderr));

    let staged = git(root, &["diff", "--cached", "--no-color"]).expect("cached");
    assert_eq!(staged.matches("\n@@ ").count() + usize::from(staged.starts_with("@@ ")), 1, "{staged}");
    assert!(staged.contains("+fifteen\n") || staged.contains("+two\n"), "{staged}");
    assert!(!staged.contains("twenty-eight"), "{staged}");
    let unstaged = git(root, &["diff", "--no-color"]).expect("unstaged");
    assert_eq!(unstaged.matches("\n@@ ").count(), 2, "{unstaged}");
}

#[test]
fn numstat_matches_parsed_counts() {
    if !require_git() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    git(root, &["init", "-q"]);
    std::fs::write(root.join("a.txt"), "one\ntwo\n").expect("write");
    std::fs::write(root.join("tab\tname.txt"), "x\n").expect("write");
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "base"]);
    std::fs::write(root.join("a.txt"), "one\nTWO\nthree\n").expect("write");
    std::fs::write(root.join("tab\tname.txt"), "y\n").expect("write");
    std::fs::write(root.join("new file.txt"), "fresh\n").expect("write");
    git(root, &["add", "-A"]);

    let numstat = git(root, &["diff", "--cached", "--numstat", "-M"]).expect("numstat");
    let patch =
        git(root, &["diff", "--cached", "--no-color", "--no-ext-diff", "--no-textconv", "-M"]).expect("diff");
    let parsed = parse_patch(&patch, &limits()).expect("parses");
    let mut expected: Vec<(u32, u32)> = numstat
        .lines()
        .map(|line| {
            let mut cols = line.split('\t');
            let add = cols.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            let del = cols.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            (add, del)
        })
        .collect();
    let mut got: Vec<(u32, u32)> = parsed.files.iter().map(|file| (file.additions, file.deletions)).collect();
    expected.sort_unstable();
    got.sort_unstable();
    assert_eq!(got, expected);
    assert_eq!(parsed.files.len(), 3);
}
