//! Round trip against real git with twelve change kinds: `git diff` output parsed by `parse_patch` must match
//! `git diff --name-status -z` and `--numstat -z`. Skips without git unless `DIRIGENT_REQUIRE_GIT` is set.

#![allow(clippy::expect_used, reason = "tests report fixture failures with expect messages")]

use std::path::Path;
use std::process::Command;

use dirigent_diff::patch::{PatchLimits, parse_patch};
use dirigent_types::diff::{FileDiff, FileStatus};

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "core.quotePath=false", "-c", "user.name=test", "-c", "user.email=test@example.invalid"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).expect("utf-8 git output")
}

fn git_present() -> bool {
    let present = Command::new("git").arg("--version").output().is_ok_and(|out| out.status.success());
    assert!(present || std::env::var_os("DIRIGENT_REQUIRE_GIT").is_none(), "git is required but missing");
    present
}

/// One expected row: (path, old path, status letter, additions, deletions).
type Row = (String, Option<String>, char, u32, u32);

/// Reads `--name-status -z -M` into (status letter, old path, new path) triples.
fn name_status(text: &str) -> Vec<(char, Option<String>, String)> {
    let mut tokens = text.split('\0').filter(|t| !t.is_empty());
    let mut rows = Vec::new();
    while let Some(code) = tokens.next() {
        let letter = code.chars().next().expect("status letter");
        if letter == 'R' || letter == 'C' {
            let old = tokens.next().expect("old path").to_owned();
            let new = tokens.next().expect("new path").to_owned();
            rows.push((letter, Some(old), new));
        } else {
            let path = tokens.next().expect("path").to_owned();
            rows.push((letter, None, path));
        }
    }
    rows
}

/// Reads `--numstat -z -M` into (additions, deletions, new path); binary entries count as zero.
fn numstat(text: &str) -> Vec<(u32, u32, String)> {
    let mut tokens = text.split('\0').filter(|t| !t.is_empty());
    let mut rows = Vec::new();
    while let Some(head) = tokens.next() {
        let mut cols = head.splitn(3, '\t');
        let add = cols.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        let del = cols.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        let path = cols.next().unwrap_or("").trim_end_matches('\t');
        if path.is_empty() {
            let _old = tokens.next();
            let new = tokens.next().expect("rename target").to_owned();
            rows.push((add, del, new));
        } else {
            rows.push((add, del, path.to_owned()));
        }
    }
    rows
}

fn status_letter(file: &FileDiff) -> char {
    match file.status {
        FileStatus::Added => 'A',
        FileStatus::Modified => 'M',
        FileStatus::Deleted => 'D',
        FileStatus::Renamed => 'R',
        FileStatus::Copied => 'C',
        FileStatus::TypeChanged => 'T',
    }
}

fn build_repo(root: &Path) {
    git(root, &["init", "-q"]);
    std::fs::write(root.join("modify.txt"), "one\ntwo\nthree\n").expect("write");
    std::fs::write(root.join("delete.txt"), "gone\n").expect("write");
    std::fs::write(root.join("r1.txt"), "moved unchanged\nline\n").expect("write");
    std::fs::write(root.join("r3.txt"), "a\nb\nc\nd\ne\nf\ng\nh\n").expect("write");
    std::fs::write(root.join("exec.sh"), "#!/bin/sh\necho hi\n").expect("write");
    std::fs::write(root.join("with space.txt"), "spaced\n").expect("write");
    std::fs::write(root.join("tab\tname.txt"), "tabbed\n").expect("write");
    std::fs::write(root.join("crlf.txt"), "x\r\ny\r\n").expect("write");
    std::fs::write(root.join("nonl.txt"), "last\nno newline").expect("write");
    std::fs::write(root.join("img.bin"), [0_u8, 1, 2, 3, 0, 255]).expect("write");
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "base"]);
}

fn apply_changes(root: &Path) {
    std::fs::write(root.join("modify.txt"), "one\nTWO\nthree\nfour\n").expect("write");
    std::fs::write(root.join("new.txt"), "fresh\n").expect("write");
    std::fs::remove_file(root.join("delete.txt")).expect("remove");
    git(root, &["mv", "r1.txt", "r2.txt"]);
    git(root, &["mv", "r3.txt", "r4.txt"]);
    std::fs::write(root.join("r4.txt"), "a\nb\nc\nD\ne\nf\ng\nh\n").expect("write");
    // The mode change is made on disk: `git add` re-stages the filesystem mode, so an index-only chmod would be lost.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(root.join("exec.sh"), std::fs::Permissions::from_mode(0o755))
            .expect("chmod");
    }
    std::fs::write(root.join("with space.txt"), "spaced again\n").expect("write");
    std::fs::write(root.join("tab\tname.txt"), "tabbed again\n").expect("write");
    std::fs::write(root.join("crlf.txt"), "x\r\nz\r\n").expect("write");
    std::fs::write(root.join("nonl.txt"), "last\nreplaced").expect("write");
    std::fs::write(root.join("img.bin"), [9_u8, 8, 7, 0]).expect("write");
    std::fs::write(root.join("empty.txt"), "").expect("write");
    git(root, &["add", "-A"]);
}

#[test]
fn twelve_changes_round_trip_against_git() {
    if !git_present() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    build_repo(root);
    apply_changes(root);

    let names = name_status(&git(root, &["diff", "--cached", "--name-status", "-z", "-M"]));
    let counts = numstat(&git(root, &["diff", "--cached", "--numstat", "-z", "-M"]));
    let patch = git(root, &["diff", "--cached", "--no-color", "--no-ext-diff", "--no-textconv", "-M"]);
    let parsed = parse_patch(&patch, &PatchLimits { max_files: 5000, max_lines: 50000 }).expect("parses");

    let mut expected: Vec<Row> = names
        .iter()
        .map(|(letter, old, new)| {
            let (add, del) =
                counts.iter().find(|(_, _, path)| path == new).map_or((0, 0), |(a, d, _)| (*a, *d));
            (new.clone(), old.clone(), *letter, add, del)
        })
        .collect();
    let mut got: Vec<Row> = parsed
        .files
        .iter()
        .map(|file| {
            (file.path.clone(), file.old_path.clone(), status_letter(file), file.additions, file.deletions)
        })
        .collect();
    expected.sort();
    got.sort();
    assert_eq!(expected.len(), 12, "twelve changed paths expected: {expected:?}");
    assert_eq!(got, expected);
    let binary = parsed.files.iter().find(|file| file.path == "img.bin").expect("binary entry");
    assert!(binary.binary);
    assert_eq!(binary.hunks.len(), 0);
}
