//! Parser of `git diff --raw --numstat -z` output into one record per file. Never panics.
//!
//! The raw records come first, then the numstat records; both are NUL-separated. A rename or copy
//! carries two paths (old, then new) in both sections. The numstat section is keyed by the new path.

use std::collections::HashMap;

use dirigent_types::FileStatus;

/// One changed file as git reported it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rec {
    /// Path in the new side of the diff.
    pub path: String,
    /// Path on the old side, set for renames and copies.
    pub old_path: Option<String>,
    /// Status letter of the raw record.
    pub status: FileStatus,
    /// Added lines, 0 for binary files.
    pub additions: u32,
    /// Removed lines, 0 for binary files.
    pub deletions: u32,
    /// True when numstat reports `-` (binary content).
    pub binary: bool,
}

/// Maps a raw status letter to a file status. Unknown letters count as modified.
fn status_of(letter: char) -> FileStatus {
    match letter {
        'A' => FileStatus::Added,
        'D' => FileStatus::Deleted,
        'R' => FileStatus::Renamed,
        'C' => FileStatus::Copied,
        'T' => FileStatus::TypeChanged,
        _ => FileStatus::Modified,
    }
}

/// Reads the raw records and then the numstat records of `bytes`.
pub(crate) fn records(bytes: &[u8]) -> Vec<Rec> {
    let toks: Vec<String> =
        bytes.split(|b| *b == 0).map(|t| String::from_utf8_lossy(t).into_owned()).collect();
    let (raw, next) = raw_records(&toks);
    let nums = numstat_records(&toks, next);
    // A raw record without a numstat line has no textual change (for example `-w` hides a whitespace-only
    // edit): git prints it in the raw section only, so it is dropped.
    raw.into_iter()
        .filter_map(|(status, path, old_path)| {
            let (additions, deletions, binary) = nums.get(&path).copied()?;
            Some(Rec { path, old_path, status, additions, deletions, binary })
        })
        .collect()
}

/// Raw section: `:<modes> <shas> <status>` then one path, or two for renames and copies.
/// Returns the records and the index of the first token after them.
fn raw_records(toks: &[String]) -> (Vec<(FileStatus, String, Option<String>)>, usize) {
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() && toks[i].starts_with(':') {
        let letter = toks[i].rsplit(' ').next().unwrap_or_default().chars().next().unwrap_or('M');
        if matches!(letter, 'R' | 'C') {
            let (Some(old), Some(new)) = (toks.get(i + 1), toks.get(i + 2)) else { break };
            out.push((status_of(letter), new.clone(), Some(old.clone())));
            i += 3;
        } else {
            let Some(path) = toks.get(i + 1) else { break };
            out.push((status_of(letter), path.clone(), None));
            i += 2;
        }
    }
    (out, i)
}

/// Numstat section, keyed by the new path. A rename line has an empty path field and the two
/// paths in the next tokens. Stops at the first malformed rename.
fn numstat_records(toks: &[String], start: usize) -> HashMap<String, (u32, u32, bool)> {
    let mut out = HashMap::new();
    let mut i = start;
    while i < toks.len() {
        let tok = &toks[i];
        if tok.is_empty() {
            i += 1;
            continue;
        }
        let mut fields = tok.splitn(3, '\t');
        let add = fields.next().unwrap_or_default();
        let del = fields.next().unwrap_or_default();
        let third = fields.next().unwrap_or_default();
        let (path, step) = if third.is_empty() {
            match toks.get(i + 2) {
                Some(new) => (new.clone(), 3),
                None => break,
            }
        } else {
            (third.to_string(), 1)
        };
        let binary = add == "-" || del == "-";
        out.insert(path, (add.parse().unwrap_or(0), del.parse().unwrap_or(0), binary));
        i += step;
    }
    out
}
