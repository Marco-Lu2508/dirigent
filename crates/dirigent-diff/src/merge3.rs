//! Three-way merge: splits base, ours and theirs into stable and conflicting chunks.
//!
//! Both sides are diffed against the base with Myers. Changes that overlap or touch in base coordinates form one
//! cluster; a cluster changed on one side only is `OursOnly` or `TheirsOnly`, a cluster changed identically is `Both`,
//! and the rest is `Conflict`. Runs between clusters are `Stable`.

use dirigent_types::merge::{ChunkKind, MergeChunk, MergeModel};
use similar::{Algorithm, DiffOp, capture_diff_slices};

use crate::lines::split_lines;

/// Bytes inspected for a NUL byte when deciding whether an input is binary.
const BINARY_PROBE_BYTES: usize = 8 * 1024;

/// Limits of a three-way merge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MergeOptions {
    /// Largest number of lines any one side may have.
    pub max_lines: usize,
}

impl Default for MergeOptions {
    fn default() -> Self {
        Self { max_lines: 200_000 }
    }
}

/// Why a three-way merge produces no model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum MergeError {
    /// One side has more lines than `MergeOptions::max_lines`.
    #[error("file has too many lines to merge")]
    TooLarge,
    /// One input contains a NUL byte in its first 8 KiB.
    #[error("file is binary")]
    Binary,
}

/// One change of a side against the base: base lines `start..end` are replaced by `lines`.
#[derive(Debug)]
struct Change<'a> {
    start: usize,
    end: usize,
    lines: Vec<&'a str>,
}

/// A run of overlapping or touching changes, in base coordinates, with the indices of each side's changes in it.
#[derive(Debug)]
struct Cluster {
    start: usize,
    end: usize,
    ours: Vec<usize>,
    theirs: Vec<usize>,
}

/// Splits three texts into a merge model.
///
/// Guarantees: a `Stable` chunk keeps its lines in `base` only; a `Both` chunk keeps the shared lines in `ours`;
/// `OursOnly`, `TheirsOnly` and `Conflict` keep all three sides. Joining any consistent choice reproduces the file.
///
/// # Errors
///
/// `TooLarge` when a side has more than `opts.max_lines` lines; `Binary` when an input has a NUL byte in its first
/// 8 KiB.
pub fn merge3(base: &str, ours: &str, theirs: &str, opts: &MergeOptions) -> Result<MergeModel, MergeError> {
    let (b, o, t) = (split_lines(base), split_lines(ours), split_lines(theirs));
    if b.len() > opts.max_lines || o.len() > opts.max_lines || t.len() > opts.max_lines {
        return Err(MergeError::TooLarge);
    }
    if [base, ours, theirs].iter().any(|text| is_binary(text)) {
        return Err(MergeError::Binary);
    }
    let ours_changes = changes(&b, &o);
    let theirs_changes = changes(&b, &t);
    let clusters = cluster(&ours_changes, &theirs_changes);

    let mut chunks = Vec::new();
    let mut prev = 0;
    for c in &clusters {
        if prev < c.start {
            chunks.push(stable(&b[prev..c.start]));
        }
        chunks.push(resolve(&b, &ours_changes, &theirs_changes, c));
        prev = c.end;
    }
    if prev < b.len() {
        chunks.push(stable(&b[prev..]));
    }
    Ok(MergeModel { chunks })
}

/// True when a NUL byte occurs in the first 8 KiB of `text`.
fn is_binary(text: &str) -> bool {
    text.as_bytes().iter().take(BINARY_PROBE_BYTES).any(|&byte| byte == 0)
}

/// The non-equal Myers operations of `base` to `side`, in base order.
fn changes<'a>(base: &[&str], side: &[&'a str]) -> Vec<Change<'a>> {
    capture_diff_slices(Algorithm::Myers, base, side)
        .into_iter()
        .filter_map(|op| match op {
            DiffOp::Equal { .. } => None,
            DiffOp::Delete { old_index, old_len, .. } => {
                Some(Change { start: old_index, end: old_index + old_len, lines: Vec::new() })
            }
            DiffOp::Insert { old_index, new_index, new_len } => Some(Change {
                start: old_index,
                end: old_index,
                lines: side[new_index..new_index + new_len].to_vec(),
            }),
            DiffOp::Replace { old_index, old_len, new_index, new_len } => Some(Change {
                start: old_index,
                end: old_index + old_len,
                lines: side[new_index..new_index + new_len].to_vec(),
            }),
        })
        .collect()
}

/// Groups both sides' changes into clusters. A change joins the open cluster when it starts at or before the
/// cluster's end (overlap or touch); a pure insertion at the same position therefore joins too.
fn cluster(ours: &[Change], theirs: &[Change]) -> Vec<Cluster> {
    // The stable sort keeps each side's own order for equal starts.
    let mut order: Vec<(usize, bool, usize)> = ours
        .iter()
        .enumerate()
        .map(|(k, c)| (c.start, true, k))
        .chain(theirs.iter().enumerate().map(|(k, c)| (c.start, false, k)))
        .collect();
    order.sort_by_key(|entry| entry.0);

    let mut clusters: Vec<Cluster> = Vec::new();
    for (start, is_ours, k) in order {
        let end = if is_ours { ours[k].end } else { theirs[k].end };
        match clusters.last_mut() {
            Some(open) if start <= open.end => {
                open.end = open.end.max(end);
                if is_ours {
                    open.ours.push(k);
                } else {
                    open.theirs.push(k);
                }
            }
            _ => {
                let (own, other) = if is_ours { (vec![k], Vec::new()) } else { (Vec::new(), vec![k]) };
                clusters.push(Cluster { start, end, ours: own, theirs: other });
            }
        }
    }
    clusters
}

/// The lines of one side over base range `start..end`: base lines between its changes, the new lines of each change.
/// `indices` selects that side's changes inside the range, in order.
fn side_lines<'a>(
    base: &[&'a str],
    changes: &[Change<'a>],
    indices: &[usize],
    start: usize,
    end: usize,
) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut pos = start;
    let mut next = 0;
    loop {
        while next < indices.len() && changes[indices[next]].start == pos {
            let change = &changes[indices[next]];
            out.extend(change.lines.iter().copied());
            pos = change.end;
            next += 1;
        }
        if pos >= end {
            break;
        }
        out.push(base[pos]);
        pos += 1;
    }
    out
}

/// Builds the chunk of one cluster and classifies it.
fn resolve(base: &[&str], ours: &[Change], theirs: &[Change], c: &Cluster) -> MergeChunk {
    let base_lines = owned(&base[c.start..c.end]);
    let ours_lines = side_lines(base, ours, &c.ours, c.start, c.end);
    let theirs_lines = side_lines(base, theirs, &c.theirs, c.start, c.end);
    let (kind, ours_keep, theirs_keep) = match (c.ours.is_empty(), c.theirs.is_empty()) {
        (false, true) => (ChunkKind::OursOnly, owned(&ours_lines), owned(&theirs_lines)),
        (true, false) => (ChunkKind::TheirsOnly, owned(&ours_lines), owned(&theirs_lines)),
        _ if ours_lines == theirs_lines => (ChunkKind::Both, owned(&ours_lines), Vec::new()),
        _ => (ChunkKind::Conflict, owned(&ours_lines), owned(&theirs_lines)),
    };
    MergeChunk { kind, base: base_lines, ours: ours_keep, theirs: theirs_keep }
}

/// A stable chunk: base lines only.
fn stable(lines: &[&str]) -> MergeChunk {
    MergeChunk { kind: ChunkKind::Stable, base: owned(lines), ours: Vec::new(), theirs: Vec::new() }
}

/// Copies borrowed lines into owned strings.
fn owned(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|line| (*line).to_owned()).collect()
}
