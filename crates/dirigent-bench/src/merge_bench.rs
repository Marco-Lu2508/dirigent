//! The merge benchmarks: `merge3_20k_ms` (three-way merge of three 20,000-line variants with 100 conflicts) and
//! `merge_compose_us_p95` (composing the result after random choices, the path the merge editor takes per keystroke).
//!
//! The variants are generated from a fixed seed. Each conflict block has one line that both sides change differently,
//! and each side also makes one edit far from the conflict, so the merge has both automatic and conflicting chunks.
//!
//! Timings are only meaningful on an idle machine; a run on a loaded machine must say so.

#![allow(
    clippy::cast_possible_truncation,
    reason = "the generator's modulus is far below u32 and usize limits"
)]

use std::collections::BTreeMap;
use std::time::Instant;

use anyhow::Context;
use dirigent_diff::compose::{compose, default_choices};
use dirigent_diff::merge3::{MergeOptions, merge3};
use dirigent_types::{ChunkChoice, MergeModel};

use crate::stats;

const SEED: u64 = 0x3E26_E033;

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
const FULL_LINES: usize = 20_000;
const FULL_CONFLICTS: usize = 100;
const FULL_WARMUPS: usize = 2;
const FULL_RUNS: usize = 7;
const FULL_COMPOSES: usize = 1_000;
const SMOKE_LINES: usize = 500;
const SMOKE_CONFLICTS: usize = 5;
const SMOKE_COMPOSES: usize = 50;

/// The three variants of one merge: base, ours and theirs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variants {
    /// Common ancestor.
    pub base: String,
    /// Our side.
    pub ours: String,
    /// Their side.
    pub theirs: String,
}

/// Generates the three variants: `lines` base lines in `conflicts` blocks. The middle line of every block is changed
/// on both sides, differently; the tenth and the ninetieth percentile lines of every block are changed on one side only.
#[must_use]
pub fn generate(lines: usize, conflicts: usize) -> Variants {
    let mut rng = Rng(SEED);
    let block = (lines / conflicts).max(10);
    let mut base = Vec::with_capacity(lines);
    for i in 0..lines {
        base.push(format!("let value_{i} = {};", rng.below(100_000)));
    }
    let mut ours = base.clone();
    let mut theirs = base.clone();
    for start in (0..lines).step_by(block) {
        let end = (start + block).min(lines);
        let span = end - start;
        if span < 10 {
            continue;
        }
        let middle = start + span / 2;
        ours[middle] = format!("let conflict_{start} = ours;");
        theirs[middle] = format!("let conflict_{start} = theirs;");
        ours[start + span / 10] = format!("let ours_edit_{start} = 1;");
        theirs[start + span * 9 / 10] = format!("let theirs_edit_{start} = 2;");
    }
    Variants { base: join(&base), ours: join(&ours), theirs: join(&theirs) }
}

/// Lines joined with newline terminators, as a file on disk would hold them.
fn join(lines: &[String]) -> String {
    let mut out = String::new();
    for line in lines {
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// A random choice for one chunk, from the choices the editor offers without custom text.
fn random_choice(rng: &mut Rng) -> ChunkChoice {
    match rng.below(6) {
        0 => ChunkChoice::Auto,
        1 => ChunkChoice::Ours,
        2 => ChunkChoice::Theirs,
        3 => ChunkChoice::OursThenTheirs,
        4 => ChunkChoice::TheirsThenOurs,
        _ => ChunkChoice::Base,
    }
}

/// Composes the model `calls` times, each time after one random choice; only the compose calls are timed.
/// Returns the 95th percentile of the compose times in microseconds.
fn compose_p95(model: &MergeModel, calls: usize) -> anyhow::Result<f64> {
    let mut choices = default_choices(model);
    let mut rng = Rng(SEED ^ 0xC0_4705E);
    let mut samples = Vec::with_capacity(calls);
    for _ in 0..calls {
        if !choices.is_empty() {
            let at = rng.below(choices.len());
            choices[at] = random_choice(&mut rng);
        }
        let began = Instant::now();
        let composed = compose(model, &choices);
        samples.push(began.elapsed().as_secs_f64() * 1_000_000.0);
        std::hint::black_box(composed);
    }
    stats::percentile(&mut samples, 95.0).context("no compose calls")
}

/// Runs both merge measurements and returns `merge3_20k_ms` (median) and `merge_compose_us_p95`.
///
/// # Errors
///
/// Fails if a merge is refused (too large or binary) or there are no timed runs.
pub fn run(smoke: bool) -> anyhow::Result<BTreeMap<String, f64>> {
    let (lines, conflicts, composes) = if smoke {
        (SMOKE_LINES, SMOKE_CONFLICTS, SMOKE_COMPOSES)
    } else {
        (FULL_LINES, FULL_CONFLICTS, FULL_COMPOSES)
    };
    let (warmups, runs) = if smoke { (0, 1) } else { (FULL_WARMUPS, FULL_RUNS) };
    let variants = generate(lines, conflicts);
    let opts = MergeOptions::default();
    let mut samples = Vec::with_capacity(runs);
    let mut model = None;
    for i in 0..warmups + runs {
        let began = Instant::now();
        let merged = merge3(&variants.base, &variants.ours, &variants.theirs, &opts)?;
        let ms = began.elapsed().as_secs_f64() * 1_000.0;
        if i >= warmups {
            samples.push(ms);
        }
        model = Some(merged);
    }
    let model = model.context("no merge runs")?;
    let median = stats::median(&mut samples).context("no timed runs")?;
    let p95 = compose_p95(&model, composes)?;
    Ok(BTreeMap::from([("merge3_20k_ms".to_owned(), median), ("merge_compose_us_p95".to_owned(), p95)]))
}
