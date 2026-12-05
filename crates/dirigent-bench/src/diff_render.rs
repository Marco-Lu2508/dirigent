//! The diff render benchmark (`diff_render_10k_ms`): the browser-side pipeline of a 10,000-line file diff, run natively
//! with the code the wasm bundle runs.
//!
//! Each timed run decodes the JSON of a `FileDiff`, counts the rows in both modes and builds the first window and a
//! window in the middle, with word spans. The text length of every cell is summed so the work cannot be optimised
//! away. The diff is generated from a fixed seed and serialised once, outside the timed runs.
//!
//! Timings are only meaningful on an idle machine; a run on a loaded machine must say so.

#![allow(
    clippy::cast_possible_truncation,
    reason = "synthetic sizes are far below every limit of these casts"
)]

use std::collections::BTreeMap;
use std::time::Instant;

use anyhow::Context;
use dirigent_diff::layout::{Cell, RowView, row_count, window_rows};
use dirigent_types::{DiffLine, DiffViewMode, FileDiff, FileStatus, Hunk, LineKind};

use crate::stats;

/// Hunks of a full run: 40 hunks of 250 changed lines is 10,000 changed lines.
const FULL_HUNKS: usize = 40;
const FULL_CHANGED: usize = 250;
/// Hunks of the smoke test: 4 hunks of 125 changed lines is 500 changed lines.
const SMOKE_HUNKS: usize = 4;
const SMOKE_CHANGED: usize = 125;
/// Unchanged lines before and after the changes of every hunk.
const CONTEXT: usize = 3;
/// Rows in every window, as the viewer mounts them.
const WINDOW: usize = 80;
const FULL_WARMUPS: usize = 2;
const FULL_RUNS: usize = 7;
const SEED: u64 = 0x0D1F_F010_0033;
const WORDS_PER_LINE: usize = 8;
const VOCAB: [&str; 16] = [
    "value", "config", "render", "window", "token", "append", "spans", "cell", "row", "hunk", "merge",
    "index", "frame", "queue", "stash", "branch",
];

/// Size of one generated diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    /// Hunks in the file.
    pub hunks: usize,
    /// Changed lines (added plus removed) in each hunk.
    pub changed: usize,
}

/// The shape of a full run.
pub const FULL: Shape = Shape { hunks: FULL_HUNKS, changed: FULL_CHANGED };
/// The shape of the smoke test.
pub const SMOKE: Shape = Shape { hunks: SMOKE_HUNKS, changed: SMOKE_CHANGED };

/// A splitmix64 generator: the same sequence for the same seed on every platform.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `0..n`; `n` must be positive.
    fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
}

/// `WORDS_PER_LINE` vocabulary words separated by spaces.
fn line_text(rng: &mut Rng) -> String {
    (0..WORDS_PER_LINE).map(|_| VOCAB[rng.below(VOCAB.len())]).collect::<Vec<_>>().join(" ")
}

/// A copy of `text` with one word replaced, so a removed and an added line share most of their words.
fn edit(text: &str, rng: &mut Rng) -> String {
    let mut words: Vec<String> = text.split(' ').map(str::to_owned).collect();
    let at = rng.below(words.len());
    VOCAB[rng.below(VOCAB.len())].clone_into(&mut words[at]);
    words.join(" ")
}

/// Builds one line and advances the old and new line counters of its kind.
fn push_line(lines: &mut Vec<DiffLine>, kind: LineKind, text: String, old: &mut u32, new: &mut u32) {
    let (old_no, new_no) = match kind {
        LineKind::Context => (Some(*old), Some(*new)),
        LineKind::Removed => (Some(*old), None),
        LineKind::Added => (None, Some(*new)),
    };
    if old_no.is_some() {
        *old += 1;
    }
    if new_no.is_some() {
        *new += 1;
    }
    lines.push(DiffLine { kind, old_no, new_no, text, no_newline: false });
}

/// One hunk: context, `changed` changed lines (a third of the edits are removed-then-added pairs), context.
fn hunk(id: usize, shape: Shape, rng: &mut Rng, old: &mut u32, new: &mut u32) -> Hunk {
    let old_start = *old;
    let new_start = *new;
    let mut lines = Vec::new();
    for _ in 0..CONTEXT {
        let text = line_text(rng);
        push_line(&mut lines, LineKind::Context, text, old, new);
    }
    let mut changed = 0;
    while changed < shape.changed {
        let base = line_text(rng);
        if shape.changed - changed >= 2 && rng.below(3) == 0 {
            let edited = edit(&base, rng);
            push_line(&mut lines, LineKind::Removed, base, old, new);
            push_line(&mut lines, LineKind::Added, edited, old, new);
            changed += 2;
        } else if rng.below(2) == 0 {
            push_line(&mut lines, LineKind::Removed, base, old, new);
            changed += 1;
        } else {
            push_line(&mut lines, LineKind::Added, base, old, new);
            changed += 1;
        }
    }
    for _ in 0..CONTEXT {
        let text = line_text(rng);
        push_line(&mut lines, LineKind::Context, text, old, new);
    }
    let count = |kind: LineKind| lines.iter().filter(|l| l.kind != kind).count();
    Hunk {
        id: id as u32,
        old_start,
        old_lines: count(LineKind::Added) as u32,
        new_start,
        new_lines: count(LineKind::Removed) as u32,
        heading: format!("fn generated_{id}()"),
        lines,
    }
}

/// The synthetic file diff of `shape`. The same shape always gives the same value.
#[must_use]
pub fn generate(shape: Shape) -> FileDiff {
    let mut rng = Rng(SEED);
    let (mut old, mut new) = (1u32, 1u32);
    let hunks: Vec<Hunk> = (0..shape.hunks).map(|id| hunk(id, shape, &mut rng, &mut old, &mut new)).collect();
    let (additions, deletions) =
        hunks.iter().flat_map(|h| &h.lines).fold((0u32, 0u32), |(a, d), line| match line.kind {
            LineKind::Added => (a + 1, d),
            LineKind::Removed => (a, d + 1),
            LineKind::Context => (a, d),
        });
    FileDiff {
        path: "src/generated/large.rs".to_owned(),
        old_path: None,
        status: FileStatus::Modified,
        binary: false,
        submodule: false,
        old_mode: Some("100644".to_owned()),
        new_mode: Some("100644".to_owned()),
        similarity: None,
        additions,
        deletions,
        hunks,
        truncated: false,
        token: "synthetic".to_owned(),
    }
}

/// Total text length of a list of rows: header text, inline text and both cells of split rows.
fn text_len(rows: &[RowView]) -> usize {
    fn cell(c: Option<&Cell>) -> usize {
        c.map_or(0, |c| c.text.len())
    }
    rows.iter()
        .map(|row| match row {
            RowView::HunkHeader { text } | RowView::Inline { text, .. } => text.len(),
            RowView::Split { left, right } => cell(left.as_ref()) + cell(right.as_ref()),
        })
        .sum()
}

/// One pass of the pipeline over the serialised diff. Returns a checksum of the work done.
fn render_once(json: &str) -> anyhow::Result<usize> {
    let file: FileDiff = serde_json::from_str(json).context("cannot decode the diff")?;
    let mut sum = 0usize;
    for mode in [DiffViewMode::Inline, DiffViewMode::Split] {
        let total = row_count(&file, mode);
        sum += total;
        for first in [0, total / 2] {
            sum += text_len(&window_rows(&file, mode, first, WINDOW, true));
        }
    }
    Ok(sum)
}

/// Runs the render pipeline and returns `diff_render_10k_ms`: the median of the timed runs, in milliseconds.
///
/// # Errors
///
/// Fails if the generated diff cannot be decoded or there are no timed runs.
pub fn run(smoke: bool) -> anyhow::Result<BTreeMap<String, f64>> {
    let (shape, warmups, runs) = if smoke { (SMOKE, 0, 1) } else { (FULL, FULL_WARMUPS, FULL_RUNS) };
    let json = serde_json::to_string(&generate(shape)).context("cannot serialise the generated diff")?;
    let mut samples = Vec::with_capacity(runs);
    for i in 0..warmups + runs {
        let began = Instant::now();
        let checksum = render_once(&json)?;
        let ms = began.elapsed().as_secs_f64() * 1_000.0;
        std::hint::black_box(checksum);
        if i >= warmups {
            samples.push(ms);
        }
    }
    let median = stats::median(&mut samples).context("no timed runs")?;
    Ok(BTreeMap::from([("diff_render_10k_ms".to_owned(), median)]))
}
