//! Acceptance tests 1 to 6 of GIT6: `Repo::status` and `parse_status_v2`, checked against the git CLI.

#![allow(clippy::unwrap_used, clippy::expect_used)]
// Fixture setup commands return their output; setup steps do not need it.
#![allow(unused_must_use)]

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::sync::Arc;
use std::time::Instant;

use dirigent_git::repo::Repo;
use dirigent_git::status::{UntrackedMode, parse_status_v2};
use dirigent_git::testkit::{FixtureRepo, Rng};
use dirigent_git::{GitConfig, GitRunner};
use dirigent_types::{ConflictKind, FileStatus, RepoStatus, StatusEntry};
use tempfile::TempDir;

/// One status row in comparable form: path, original path, index, worktree, untracked.
type Row = (String, Option<String>, Option<FileStatus>, Option<FileStatus>, bool);

/// A runner whose git home is a fresh temporary directory that outlives the test.
fn runner() -> Arc<GitRunner> {
    let home = TempDir::new().unwrap().keep().join("home");
    GitRunner::new(GitConfig { home, ..GitConfig::default() })
}

async fn status_of(repo: &FixtureRepo, mode: UntrackedMode) -> RepoStatus {
    let opened = Repo::open(&runner(), repo.root()).await.unwrap();
    opened.status(mode).await.unwrap()
}

fn rows_of(status: &RepoStatus) -> Vec<Row> {
    status
        .entries
        .iter()
        .map(|e| (e.path.clone(), e.orig_path.clone(), e.index, e.worktree, e.untracked))
        .collect()
}

fn find<'a>(status: &'a RepoStatus, path: &str) -> &'a StatusEntry {
    status.entries.iter().find(|e| e.path == path).expect("entry present")
}

fn map_char(c: char) -> Option<FileStatus> {
    match c {
        'M' => Some(FileStatus::Modified),
        'A' => Some(FileStatus::Added),
        'D' => Some(FileStatus::Deleted),
        'R' => Some(FileStatus::Renamed),
        'C' => Some(FileStatus::Copied),
        'T' => Some(FileStatus::TypeChanged),
        _ => None,
    }
}

/// Rows of `git status --porcelain=v1 -z <untracked>`, sorted by path. A rename record is followed by
/// a record with the original path.
fn oracle_rows(repo: &FixtureRepo, untracked: &str) -> Vec<Row> {
    let out = repo.git(&["status", "--porcelain=v1", "-z", untracked]);
    let mut recs = out.split('\0').filter(|r| !r.is_empty());
    let mut rows = Vec::new();
    while let Some(rec) = recs.next() {
        let mut chars = rec.chars();
        let x = chars.next().unwrap();
        let y = chars.next().unwrap();
        let path = rec[3..].to_string();
        if x == '?' {
            rows.push((path, None, None, None, true));
            continue;
        }
        let orig = if x == 'R' || x == 'C' { recs.next().map(str::to_string) } else { None };
        rows.push((path, orig, map_char(x), map_char(y), false));
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows
}

/// A repository with every state of acceptance test 1.
fn fixture_states() -> FixtureRepo {
    let repo = FixtureRepo::new();
    repo.write_bytes("mod_u.txt", b"a\n");
    repo.write_bytes("mod_s.txt", b"b\n");
    repo.write_bytes("both.txt", b"c\n");
    repo.write_bytes("del_s.txt", b"d\n");
    repo.write_bytes("del_u.txt", b"e\n");
    repo.write_bytes("old name.txt", b"f\n");
    repo.write_bytes(".gitignore", b"ignored.log\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", "base"]);
    repo.write_bytes("mod_u.txt", b"a2\n");
    repo.write_bytes("mod_s.txt", b"b2\n");
    repo.git(&["add", "mod_s.txt"]);
    repo.write_bytes("both.txt", b"c2\n");
    repo.git(&["add", "both.txt"]);
    repo.write_bytes("both.txt", b"c3\n");
    repo.write_bytes("added.txt", b"g\n");
    repo.git(&["add", "added.txt"]);
    repo.git(&["rm", "-q", "del_s.txt"]);
    std::fs::remove_file(repo.root().join("del_u.txt")).unwrap();
    repo.git(&["mv", "old name.txt", "new name.txt"]);
    repo.write_bytes("untracked.txt", b"h\n");
    repo.write_bytes("d/inner.txt", b"i\n");
    repo.write_bytes("ignored.log", b"j\n");
    repo
}

#[tokio::test]
async fn entries_match_porcelain_v1_oracle_in_both_untracked_modes() {
    let repo = fixture_states();
    for (mode, flag) in [(UntrackedMode::Normal, "-unormal"), (UntrackedMode::All, "-uall")] {
        let status = status_of(&repo, mode).await;
        assert_eq!(rows_of(&status), oracle_rows(&repo, flag), "mode {flag}");
    }
}

#[tokio::test]
async fn unborn_detached_and_upstream_heads() {
    let fresh = FixtureRepo::new();
    fresh.write_bytes("staged.txt", b"s\n");
    fresh.git(&["add", "staged.txt"]);
    let status = status_of(&fresh, UntrackedMode::Normal).await;
    assert!(status.head.unborn);
    assert_eq!(status.head.oid, None);
    assert_eq!(find(&status, "staged.txt").index, Some(FileStatus::Added));

    let repo = FixtureRepo::new();
    repo.write_bytes("a.txt", b"a\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", "c1"]);
    repo.git(&["checkout", "-q", "--detach"]);
    let status = status_of(&repo, UntrackedMode::Normal).await;
    assert!(status.head.detached);
    assert_eq!(status.head.branch, None);

    repo.git(&["checkout", "-q", "-b", "work"]);
    repo.git(&["branch", "up"]);
    repo.write_bytes("a.txt", b"a2\n");
    repo.git(&["commit", "-q", "-am", "c2"]);
    repo.git(&["checkout", "-q", "up"]);
    repo.write_bytes("b.txt", b"b\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", "c3"]);
    repo.git(&["checkout", "-q", "work"]);
    repo.git(&["branch", "--set-upstream-to=up"]);
    let status = status_of(&repo, UntrackedMode::Normal).await;
    assert_eq!(status.head.upstream.as_deref(), Some("up"));
    let counts = repo.git(&["rev-list", "--left-right", "--count", "HEAD...up"]);
    let mut it = counts.split_whitespace().map(|n| n.parse::<u32>().unwrap());
    assert_eq!(status.head.ahead, it.next());
    assert_eq!(status.head.behind, it.next());
}

#[tokio::test]
async fn conflicted_merge_reports_conflict_kinds_without_stage_columns() {
    let repo = FixtureRepo::conflicted_merge();
    let status = status_of(&repo, UntrackedMode::Normal).await;
    let f = find(&status, "f.txt");
    assert_eq!(f.conflict, Some(ConflictKind::BothModified));
    assert_eq!((f.index, f.worktree), (None, None));
    let g = find(&status, "g.txt");
    assert_eq!(g.conflict, Some(ConflictKind::DeletedByThem));
    assert_eq!((g.index, g.worktree), (None, None));
    assert_eq!(find(&status, "h.txt").conflict, None);
}

#[tokio::test]
async fn twenty_five_thousand_untracked_files_are_capped() {
    let repo = FixtureRepo::new();
    repo.write_bytes("seed.txt", b"s\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", "seed"]);
    for i in 0..25_000u32 {
        repo.write_bytes(&format!("f{i:05}.txt"), b"x\n");
    }
    let opened = Repo::open(&runner(), repo.root()).await.unwrap();
    let started = Instant::now();
    let status = opened.status(UntrackedMode::Normal).await.unwrap();
    let elapsed = started.elapsed();
    assert_eq!(status.entries.len(), 20_000);
    assert!(status.truncated);
    assert!(elapsed.as_secs_f64() < 5.0, "status took {elapsed:?}");
}

#[tokio::test]
async fn non_utf8_path_is_listed_lossily() {
    let repo = FixtureRepo::new();
    repo.write_bytes("ok.txt", b"ok\n");
    let bad = OsStr::from_bytes(b"bad\xff.txt");
    std::fs::write(repo.root().join(bad), b"x\n").unwrap();
    let status = status_of(&repo, UntrackedMode::Normal).await;
    assert!(status.entries.iter().any(|e| e.untracked && e.path.contains('\u{FFFD}')));
}

/// Byte fixtures under `tests/fixtures/status`, read by name.
fn fixture_bytes(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/status").join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

#[test]
fn hand_written_fixtures_parse_to_expected_entries() {
    let ordinary = parse_status_v2(&fixture_bytes("ordinary.bin")).unwrap();
    let e = find(&ordinary, "x.txt");
    assert_eq!((e.index, e.worktree, e.untracked), (None, Some(FileStatus::Modified), false));
    let renamed = parse_status_v2(&fixture_bytes("rename.bin")).unwrap();
    let e = find(&renamed, "new name.txt");
    assert_eq!(e.orig_path.as_deref(), Some("old name.txt"));
    assert_eq!(e.index, Some(FileStatus::Renamed));
    let unmerged = parse_status_v2(&fixture_bytes("unmerged.bin")).unwrap();
    assert_eq!(find(&unmerged, "f.txt").conflict, Some(ConflictKind::BothModified));
    let headers = parse_status_v2(&fixture_bytes("headers.bin")).unwrap();
    assert!(headers.head.unborn);
    assert_eq!(headers.head.branch.as_deref(), Some("main"));
}

#[test]
fn three_hundred_truncated_or_mutated_inputs_never_panic() {
    let names = ["ordinary.bin", "rename.bin", "unmerged.bin", "untracked.bin", "headers.bin"];
    let mut rng = Rng::new(0x6A17_0006);
    let mut cases = 0usize;
    for name in names {
        let base = fixture_bytes(name);
        for cut in 0..base.len() {
            let _ = parse_status_v2(&base[..cut]);
            cases += 1;
        }
    }
    while cases < 300 {
        let name = names[usize::try_from(rng.below(names.len() as u64)).unwrap()];
        let mut bytes = fixture_bytes(name);
        for _ in 0..=rng.below(3) {
            let at = usize::try_from(rng.below(bytes.len() as u64)).unwrap();
            bytes[at] = u8::try_from(rng.below(256)).unwrap();
        }
        let _ = parse_status_v2(&bytes);
        cases += 1;
    }
    assert!(cases >= 300);
}
