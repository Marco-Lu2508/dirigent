//! Text diff builder: turns two texts into a `FileDiff` with hunks.

use std::time::Duration;

use dirigent_types::diff::{DiffLine, FileDiff, FileStatus, Hunk, LineKind};
use similar::{ChangeTag, DiffOp, TextDiff};

use crate::lines::split_lines;

/// Options of a text diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffOptions {
    /// Unchanged lines shown around each change.
    pub context: u32,
    /// Compare lines after collapsing runs of spaces and tabs and trimming them; display text stays original.
    pub ignore_whitespace: bool,
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self { context: 3, ignore_whitespace: false }
    }
}

/// Diffs two texts into a [`FileDiff`] with hunks numbered from 0.
///
/// Equal texts give no hunks. Line numbers are 1-based. An empty hunk side names the line before it
/// as its start, as git does. The diff has no timeout and always completes.
#[must_use]
pub fn diff_texts(old: &str, new: &str, old_path: &str, new_path: &str, opts: &DiffOptions) -> FileDiff {
    build(old, new, old_path, new_path, opts, None)
}

/// Like [`diff_texts`], but gives up on the line diff after `timeout` and returns the coarser result
/// that similar produces at that point. Never compiled for WebAssembly.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn diff_texts_with_timeout(
    old: &str,
    new: &str,
    old_path: &str,
    new_path: &str,
    opts: &DiffOptions,
    timeout: Duration,
) -> FileDiff {
    build(old, new, old_path, new_path, opts, Some(timeout))
}

/// Shared body of both entry points. `old_path` is accepted for signature parity with the git
/// parser; `old_path` stays `None` because only git reports renames and copies.
fn build(
    old: &str,
    new: &str,
    _old_path: &str,
    new_path: &str,
    opts: &DiffOptions,
    timeout: Option<Duration>,
) -> FileDiff {
    let old_lines = split_lines(old);
    let new_lines = split_lines(new);
    let old_keys: Vec<String> = old_lines.iter().map(|l| comparison_key(l, opts.ignore_whitespace)).collect();
    let new_keys: Vec<String> = new_lines.iter().map(|l| comparison_key(l, opts.ignore_whitespace)).collect();
    let old_refs: Vec<&str> = old_keys.iter().map(String::as_str).collect();
    let new_refs: Vec<&str> = new_keys.iter().map(String::as_str).collect();

    let mut config = TextDiff::configure();
    if let Some(limit) = timeout {
        config.timeout(limit);
    }
    let diff = config.diff_slices(&old_refs, &new_refs);

    let context = usize::try_from(opts.context).unwrap_or(usize::MAX);
    let hunks = hunks_of(&diff, &old_lines, &new_lines, context);
    FileDiff {
        path: new_path.to_owned(),
        old_path: None,
        status: file_status(old, new),
        binary: false,
        submodule: false,
        old_mode: None,
        new_mode: None,
        similarity: None,
        additions: count_lines(&hunks, LineKind::Added),
        deletions: count_lines(&hunks, LineKind::Removed),
        hunks,
        truncated: false,
        token: String::new(),
    }
}

/// Turns grouped diff operations into hunks with their line numbers and text.
fn hunks_of(
    diff: &TextDiff<'_, '_, str>,
    old_lines: &[&str],
    new_lines: &[&str],
    context: usize,
) -> Vec<Hunk> {
    diff.grouped_ops(context)
        .iter()
        .enumerate()
        .filter_map(|(id, group)| {
            let mut hunk = hunk_of(diff, group, old_lines, new_lines)?;
            hunk.id = to_u32(id);
            Some(hunk)
        })
        .collect()
}

/// Builds one hunk from a group of operations; `None` only for an empty group.
fn hunk_of(
    diff: &TextDiff<'_, '_, str>,
    group: &[DiffOp],
    old_lines: &[&str],
    new_lines: &[&str],
) -> Option<Hunk> {
    let first = group.first()?;
    let last = group.last()?;
    let old_start = first.old_range().start;
    let new_start = first.new_range().start;
    let old_count = last.old_range().end - old_start;
    let new_count = last.new_range().end - new_start;

    let mut lines = Vec::new();
    for op in group {
        for change in diff.iter_changes(op) {
            lines.push(diff_line(&change, old_lines, new_lines));
        }
    }
    Some(Hunk {
        id: 0,
        old_start: range_start(old_start, old_count),
        old_lines: to_u32(old_count),
        new_start: range_start(new_start, new_count),
        new_lines: to_u32(new_count),
        heading: String::new(),
        lines,
    })
}

/// Converts one change into a hunk line, reading the display text from the original lines.
fn diff_line(change: &similar::Change<&str>, old_lines: &[&str], new_lines: &[&str]) -> DiffLine {
    let (kind, raw) = match change.tag() {
        ChangeTag::Equal => (LineKind::Context, change.old_index().and_then(|i| old_lines.get(i))),
        ChangeTag::Delete => (LineKind::Removed, change.old_index().and_then(|i| old_lines.get(i))),
        ChangeTag::Insert => (LineKind::Added, change.new_index().and_then(|i| new_lines.get(i))),
    };
    let raw = raw.copied().unwrap_or("");
    DiffLine {
        kind,
        old_no: match kind {
            LineKind::Added => None,
            _ => change.old_index().map(|i| to_u32(i + 1)),
        },
        new_no: match kind {
            LineKind::Removed => None,
            _ => change.new_index().map(|i| to_u32(i + 1)),
        },
        text: raw.strip_suffix('\n').unwrap_or(raw).to_owned(),
        no_newline: !raw.is_empty() && !raw.ends_with('\n'),
    }
}

/// The 1-based start of a hunk side; an empty side names the line before it (git's `@@ -3,0 +4,2 @@`).
fn range_start(zero_based: usize, len: usize) -> u32 {
    if len == 0 { to_u32(zero_based) } else { to_u32(zero_based + 1) }
}

/// The text a line is compared by: the line itself, or with whitespace runs collapsed when asked.
fn comparison_key(line: &str, ignore_whitespace: bool) -> String {
    if !ignore_whitespace {
        return line.to_owned();
    }
    line.split([' ', '\t']).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
}

fn count_lines(hunks: &[Hunk], kind: LineKind) -> u32 {
    let count: usize = hunks.iter().map(|h| h.lines.iter().filter(|l| l.kind == kind).count()).sum();
    to_u32(count)
}

/// `Added` when only the new text has content, `Deleted` for the reverse, else `Modified`.
fn file_status(old: &str, new: &str) -> FileStatus {
    match (old.is_empty(), new.is_empty()) {
        (true, false) => FileStatus::Added,
        (false, true) => FileStatus::Deleted,
        _ => FileStatus::Modified,
    }
}

fn to_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}
