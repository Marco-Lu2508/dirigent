//! Acceptance tests of the text diff builder (task GIT1).

use std::process::Command;

use dirigent_diff::build::{DiffOptions, diff_texts};
use dirigent_diff::lines::{join_lines, split_lines};
use dirigent_types::diff::{FileStatus, LineKind};

/// Deterministic pseudo-random generator (LCG); tests must not depend on a random crate.
struct Gen(u64);

impl Gen {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn pick(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    /// A text of 0..=12 lines from a small alphabet, sometimes CRLF, sometimes without a final newline.
    fn text(&mut self) -> String {
        const WORDS: [&str; 5] = ["alpha", "beta", "gamma", "", "delta  x"];
        let count = self.pick(13);
        let crlf = self.pick(4) == 0;
        let mut out = String::new();
        for i in 0..count {
            let word = usize::try_from(self.pick(5)).unwrap_or(0);
            out.push_str(WORDS[word]);
            out.push_str(&i.to_string());
            if i + 1 < count || self.pick(3) != 0 {
                out.push_str(if crlf { "\r\n" } else { "\n" });
            }
        }
        out
    }
}

/// `count` lines of the form `prefix N\n`, numbered from 0.
fn numbered(prefix: &str, count: usize) -> String {
    let mut out = String::new();
    for i in 0..count {
        out.push_str(prefix);
        out.push(' ');
        out.push_str(&i.to_string());
        out.push('\n');
    }
    out
}

fn diff(old: &str, new: &str) -> dirigent_types::diff::FileDiff {
    diff_texts(old, new, "f.txt", "f.txt", &DiffOptions::default())
}

fn headers(old: &str, new: &str, context: u32) -> Vec<(u32, u32, u32, u32)> {
    let opts = DiffOptions { context, ignore_whitespace: false };
    diff_texts(old, new, "f.txt", "f.txt", &opts)
        .hunks
        .iter()
        .map(|h| (h.old_start, h.old_lines, h.new_start, h.new_lines))
        .collect()
}

/// Hunk headers `(old_start, old_lines, new_start, new_lines)` from `git diff --no-index`, or `None` when git is absent.
fn git_headers(old: &str, new: &str) -> Option<Vec<(u32, u32, u32, u32)>> {
    let dir = tempfile::Builder::new().prefix("gitparity").tempdir_in(scratch()).ok()?;
    let a = dir.path().join("a.txt");
    let b = dir.path().join("b.txt");
    std::fs::write(&a, old).ok()?;
    std::fs::write(&b, new).ok()?;
    let out = Command::new("git")
        .args(["diff", "--no-index", "--no-color", "-U3", "--"])
        .arg(&a)
        .arg(&b)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    Some(text.lines().filter_map(parse_header).collect())
}

fn scratch() -> std::path::PathBuf {
    std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, std::path::PathBuf::from)
}

/// Parses `@@ -a[,b] +c[,d] @@`; a missing count means 1.
fn parse_header(line: &str) -> Option<(u32, u32, u32, u32)> {
    let rest = line.strip_prefix("@@ -")?;
    let (old, rest) = rest.split_once(" +")?;
    let (new, _) = rest.split_once(" @@")?;
    let pair = |s: &str| -> Option<(u32, u32)> {
        match s.split_once(',') {
            Some((a, b)) => Some((a.parse().ok()?, b.parse().ok()?)),
            None => Some((s.parse().ok()?, 1)),
        }
    };
    let (os, ol) = pair(old)?;
    let (ns, nl) = pair(new)?;
    Some((os, ol, ns, nl))
}

#[test]
fn split_and_join_round_trip() {
    assert_eq!(split_lines("a\nb"), vec!["a\n", "b"]);
    assert_eq!(split_lines(""), Vec::<&str>::new());
    let mut rng = Gen(7);
    for _ in 0..50 {
        let text = rng.text();
        assert_eq!(join_lines(&split_lines(&text)), text);
    }
}

#[test]
fn one_changed_line_gives_one_hunk() {
    let d = diff("a\nb\nc\n", "a\nB\nc\n");
    assert_eq!(d.hunks.len(), 1);
    let h = &d.hunks[0];
    assert_eq!((h.old_start, h.old_lines, h.new_start, h.new_lines), (1, 3, 1, 3));
    let kinds: Vec<LineKind> = h.lines.iter().map(|l| l.kind).collect();
    assert_eq!(kinds, [LineKind::Context, LineKind::Removed, LineKind::Added, LineKind::Context]);
    let texts: Vec<&str> = h.lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["a", "b", "B", "c"]);
    assert_eq!((d.additions, d.deletions), (1, 1));
    assert_eq!(d.status, FileStatus::Modified);
    assert_eq!(d.token, "");
    assert!(!d.binary);
}

#[test]
fn insertion_at_top_starts_at_zero() {
    let d = diff("", "x\ny\n");
    assert_eq!(d.status, FileStatus::Added);
    let h = &d.hunks[0];
    assert_eq!((h.old_start, h.old_lines, h.new_start, h.new_lines), (0, 0, 1, 2));
}

#[test]
fn equal_texts_have_no_hunks() {
    assert_eq!(diff("same\n", "same\n").hunks, Vec::new());
}

#[test]
fn forty_separated_edits_in_long_text_give_forty_hunks() {
    let old = numbered("line", 10_000);
    let mut new_lines: Vec<String> = old.lines().map(|l| format!("{l}\n")).collect();
    for k in 0..40 {
        new_lines[k * 250 + 100] = format!("changed {k}\n");
    }
    let new = new_lines.concat();
    let d = diff(&old, &new);
    assert_eq!(d.hunks.len(), 40);
    assert_eq!(d.additions, 40);
    assert_eq!(d.deletions, 40);
    assert!(d.hunks.iter().enumerate().all(|(i, h)| h.id == u32::try_from(i).unwrap_or(u32::MAX)));
}

#[test]
fn missing_final_newline_on_new_side_only() {
    let d = diff("a\nb\n", "a\nb");
    let lines = &d.hunks[0].lines;
    let removed = lines.iter().find(|l| l.kind == LineKind::Removed).map(|l| l.no_newline);
    let added = lines.iter().find(|l| l.kind == LineKind::Added).map(|l| l.no_newline);
    assert_eq!(removed, Some(false));
    assert_eq!(added, Some(true));
}

#[test]
fn context_width_sets_lines_around_a_change() {
    let old = numbered("line", 20);
    let new = old.replace("line 9\n", "LINE 9\n");
    let d = diff(&old, &new);
    assert_eq!(d.hunks.len(), 1);
    let h = &d.hunks[0];
    assert_eq!((h.old_start, h.old_lines, h.new_start, h.new_lines), (7, 7, 7, 7));
    assert_eq!(h.lines.len(), 3 + 1 + 1 + 3);
}

/// A long-ish text with one or two line edits, so that most pairs share context with each other.
fn similar_pair(rng: &mut Gen) -> (String, String) {
    let count = 5 + rng.pick(25);
    let old = numbered("row", usize::try_from(count).unwrap_or(0));
    let mut lines: Vec<String> = old.lines().map(|l| format!("{l}\n")).collect();
    for _ in 0..=rng.pick(2) {
        let at = usize::try_from(rng.pick(count)).unwrap_or(0);
        lines[at] = format!("edit {at}\n");
    }
    (old, lines.concat())
}

#[test]
fn hunk_headers_match_git_no_index() {
    if Command::new("git").arg("--version").output().is_err() {
        assert!(std::env::var_os("DIRIGENT_REQUIRE_GIT").is_none(), "git is required");
        return;
    }
    let mut rng = Gen(42);
    for _ in 0..30 {
        let (old, new) = similar_pair(&mut rng);
        let Some(expected) = git_headers(&old, &new) else { continue };
        assert_eq!(headers(&old, &new, 3), expected, "old={old:?} new={new:?}");
    }
}

#[test]
fn whitespace_only_change_is_ignored_when_asked() {
    let opts = DiffOptions { context: 3, ignore_whitespace: true };
    let d = diff_texts("a  b\n", "a b\n", "f.txt", "f.txt", &opts);
    assert_eq!(d.hunks, Vec::new());
    let strict = diff("a  b\n", "a b\n");
    assert_eq!(strict.hunks.len(), 1);
}
