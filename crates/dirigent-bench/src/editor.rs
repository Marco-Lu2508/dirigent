//! Editor benchmark scenarios ED-B1..ED-B4 (P2-editor-2 section 7): the budgets, the scenario registry and the
//! deterministic Rust source generator that ED22, ED29 and the scenario tests share.
//!
//! The scenarios are declared here but not run: ED29 runs them. ED-B1 and ED-B2 run in the browser harness,
//! ED-B3 and ED-B4 run natively against `dirigent-search`, which ED8 builds and ED29 adds as a dependency.

use crate::budget::Budget;

/// ED-B1: keystroke to changed row render on a 50,000-line rope, p95. Source: ARCHITECTURE section 7 composer row.
pub const ED_B1_KEYSTROKE: Budget = Budget {
    metric: "editor_keystroke_p95_ms",
    limit: 8.0,
    description: "ED-B1 keystroke to changed row render, 50,000-line rope (p95)",
};

/// ED-B2: rope load of a 50,000-line file in WASM. Source: D13 proposal (measured in ED29, browser).
pub const ED_B2_ROPE_LOAD: Budget = Budget {
    metric: "editor_rope_load_50k_ms",
    limit: 100.0,
    description: "ED-B2 rope load of a 50,000-line file in WASM",
};

/// ED-B3: file finder query over 100,000 paths, p95. Source: D13 proposal, needs Q2 approval before enforcement.
pub const ED_B3_FINDER: Budget = Budget {
    metric: "editor_finder_100k_p95_ms",
    limit: 50.0,
    description: "ED-B3 file finder query, 100,000 paths (p95)",
};

/// ED-B4: content search over 100,000 warm files, first batch. Source: D8.
pub const ED_B4_FIRST_BATCH: Budget = Budget {
    metric: "editor_search_first_batch_ms",
    limit: 150.0,
    description: "ED-B4 content search, 100,000 files warm, first batch",
};

/// ED-B4: content search over 100,000 warm files, last batch p95. Source: D8, needs Q2 approval before enforcement.
pub const ED_B4_LAST_BATCH: Budget = Budget {
    metric: "editor_search_last_batch_p95_ms",
    limit: 1_000.0,
    description: "ED-B4 content search, 100,000 files warm, last batch (p95)",
};

/// One editor scenario: its id, its budgets and whether it can run in this build.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EditorScenario {
    /// Scenario id as written in P2-editor-2 section 7.
    pub id: &'static str,
    /// The budgets the scenario enforces.
    pub budgets: &'static [Budget],
    /// False until its runner exists (ED29). A scenario that needs `dirigent-search` stays false until ED8 lands.
    pub runnable: bool,
}

/// The editor scenario registry, in section 7 order.
pub const SCENARIOS: [EditorScenario; 4] = [
    EditorScenario { id: "ED-B1", budgets: &[ED_B1_KEYSTROKE], runnable: false },
    EditorScenario { id: "ED-B2", budgets: &[ED_B2_ROPE_LOAD], runnable: false },
    EditorScenario { id: "ED-B3", budgets: &[ED_B3_FINDER], runnable: false },
    EditorScenario { id: "ED-B4", budgets: &[ED_B4_FIRST_BATCH, ED_B4_LAST_BATCH], runnable: false },
];

/// Fixed vocabulary the generator draws tokens from. Changing it changes every generated corpus.
const VOCABULARY: [&str; 16] = [
    "fn", "let", "mut", "struct", "impl", "match", "return", "self", "value", "buffer", "line", "index",
    "text", "Vec", "String", "Option",
];

/// splitmix64: a small deterministic generator. The same seed always yields the same sequence.
struct SplitMix64(u64);

impl SplitMix64 {
    /// The next 64 random bits.
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// An index in `0..n`. `n` must be non-zero.
    fn index(&mut self, n: usize) -> usize {
        let modulus = u64::try_from(n).unwrap_or(u64::MAX).max(1);
        usize::try_from(self.next_u64() % modulus).unwrap_or(0)
    }
}

/// Generates a synthetic Rust-like source file with exactly `lines` lines, each terminated by `\n`.
///
/// Output depends only on `lines` and `seed`: the same arguments give the same bytes on every machine and run.
/// Each line holds 1 to 6 tokens drawn from a fixed vocabulary.
#[must_use]
pub fn gen_rust_source(lines: usize, seed: u64) -> String {
    let mut rng = SplitMix64(seed);
    let mut out = String::with_capacity(lines.saturating_mul(24));
    for _ in 0..lines {
        let tokens = 1 + rng.index(6);
        for position in 0..tokens {
            if position > 0 {
                out.push(' ');
            }
            out.push_str(VOCABULARY[rng.index(VOCABULARY.len())]);
        }
        out.push('\n');
    }
    out
}
