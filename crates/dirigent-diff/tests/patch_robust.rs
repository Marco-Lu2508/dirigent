//! Robustness and limit tests of the patch parser: truncated and mutated inputs never panic, caps truncate.

#![allow(clippy::expect_used, reason = "tests report fixture failures with expect messages")]

use dirigent_diff::patch::{PatchLimits, parse_patch};

const FIXTURES: [&str; 6] = [
    include_str!("fixtures/patches/quoted_path.patch"),
    include_str!("fixtures/patches/copy.patch"),
    include_str!("fixtures/patches/git_binary.patch"),
    include_str!("fixtures/patches/submodule.patch"),
    include_str!("fixtures/patches/two_hunks_headings.patch"),
    include_str!("fixtures/patches/no_newline_both.patch"),
];

/// Seeded splitmix64, so every run sees the same mutations.
struct SplitMix(u64);

impl SplitMix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(bound).unwrap_or(1)).unwrap_or(0)
    }
}

fn limits() -> PatchLimits {
    PatchLimits { max_files: 5000, max_lines: 50000 }
}

#[test]
fn truncated_prefixes_never_panic() {
    for fixture in FIXTURES {
        let bytes = fixture.as_bytes();
        for cut in 0..200.min(bytes.len() + 1) {
            let prefix_len = cut * bytes.len() / 200;
            let prefix = String::from_utf8_lossy(&bytes[..prefix_len]);
            let _ = parse_patch(&prefix, &limits());
        }
    }
}

#[test]
fn byte_mutations_never_panic() {
    let mut rng = SplitMix(0xD1A6_E4F7);
    for fixture in FIXTURES {
        for _ in 0..200 {
            let mut bytes = fixture.as_bytes().to_vec();
            let index = rng.below(bytes.len());
            bytes[index] = u8::try_from(rng.next() % 256).unwrap_or(b'x');
            let text = String::from_utf8_lossy(&bytes);
            let _ = parse_patch(&text, &limits());
        }
    }
}

#[test]
fn file_cap_truncates_the_list() {
    let block = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-a\n+b\n";
    let patch = block.repeat(6000);
    let parsed = parse_patch(&patch, &PatchLimits { max_files: 5000, max_lines: 50000 }).expect("parses");
    assert_eq!(parsed.files.len(), 5000);
    assert!(parsed.truncated);
}

#[test]
fn line_cap_truncates_one_file() {
    let mut patch = String::from("diff --git a/big b/big\n--- a/big\n+++ b/big\n@@ -1,60000 +1,60000 @@\n");
    for _ in 0..60_000 {
        patch.push_str("+line\n");
    }
    let parsed = parse_patch(&patch, &limits()).expect("parses");
    let file = &parsed.files[0];
    assert!(file.truncated);
    let lines: usize = file.hunks.iter().map(|hunk| hunk.lines.len()).sum();
    assert!(lines <= 50000, "got {lines} lines");
    assert!(parsed.truncated);
}
