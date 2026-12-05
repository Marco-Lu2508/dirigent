//! Differential test of the three-way merge against `git merge-file` (task GIT4): 300 seeded triples.
//! Skips without git unless `DIRIGENT_REQUIRE_GIT` is set.

#![allow(clippy::expect_used, reason = "tests report fixture failures with expect messages")]

use std::process::Command;

use dirigent_diff::compose::{compose, default_choices};
use dirigent_diff::merge3::{MergeOptions, merge3};
use dirigent_types::merge::ChunkKind;

/// Words of the generated lines: small vocabulary so that sides collide often.
const VOCAB: [&str; 12] =
    ["red", "green", "blue", "cyan", "amber", "plum", "gray", "teal", "ink", "sun", "sky", "oak"];

/// Deterministic splitmix64 generator; no random crate.
struct Gen(u64);

impl Gen {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A value in `0..n`.
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(n).expect("small")).expect("fits")
    }

    /// A random line made of two vocabulary words and a number, newline-terminated.
    fn line(&mut self) -> String {
        format!("{} {} {}\n", VOCAB[self.below(12)], VOCAB[self.below(12)], self.below(4))
    }
}

/// A base of 5-40 lines.
fn base_lines(g: &mut Gen) -> Vec<String> {
    let n = 5 + g.below(36);
    (0..n).map(|_| g.line()).collect()
}

/// Applies 0-6 random edits (replace, insert, delete) to a copy of `base`.
fn edit(g: &mut Gen, base: &[String]) -> Vec<String> {
    let mut out = base.to_vec();
    for _ in 0..g.below(7) {
        match g.below(3) {
            0 if !out.is_empty() => {
                let at = g.below(out.len());
                out[at] = g.line();
            }
            1 => {
                let at = g.below(out.len() + 1);
                out.insert(at, g.line());
            }
            _ if !out.is_empty() => {
                let at = g.below(out.len());
                out.remove(at);
            }
            _ => {}
        }
    }
    out
}

/// Git's `merge-file -p` on the three texts: (exit code, merged output).
fn git_merge(base: &str, ours: &str, theirs: &str) -> Option<(i32, String)> {
    let dir = tempfile::tempdir().expect("tempdir");
    let (b, o, t) = (dir.path().join("b"), dir.path().join("o"), dir.path().join("t"));
    std::fs::write(&b, base).expect("write");
    std::fs::write(&o, ours).expect("write");
    std::fs::write(&t, theirs).expect("write");
    let output = Command::new("git").args(["merge-file", "-p"]).arg(&o).arg(&b).arg(&t).output().ok()?;
    let code = output.status.code()?;
    Some((code, String::from_utf8(output.stdout).expect("utf8")))
}

#[test]
fn three_hundred_triples_agree_with_git_merge_file() {
    let present = Command::new("git").arg("--version").output().is_ok_and(|out| out.status.success());
    assert!(present || std::env::var_os("DIRIGENT_REQUIRE_GIT").is_none(), "git is required but missing");
    if !present {
        return;
    }
    let mut disagreements = Vec::new();
    for seed in 0..300_u64 {
        let mut g = Gen(seed);
        let base = base_lines(&mut g);
        let ours = edit(&mut g, &base);
        let theirs = edit(&mut g, &base);
        let (base_t, ours_t, theirs_t) = (base.concat(), ours.concat(), theirs.concat());
        let Some((code, git_text)) = git_merge(&base_t, &ours_t, &theirs_t) else { continue };
        let model = merge3(&base_t, &ours_t, &theirs_t, &MergeOptions::default()).expect("merges");
        let conflicts = model.chunks.iter().filter(|c| c.kind == ChunkKind::Conflict).count();
        let composed = compose(&model, &default_choices(&model));
        let ours_conflicts = conflicts > 0;
        let git_conflicts = code != 0;
        let text_ok = git_conflicts || composed.text == git_text;
        if ours_conflicts != git_conflicts || !text_ok {
            disagreements.push(format!(
                "seed {seed}: merge3 conflicts={conflicts} git exit={code}\nbase={base_t:?}\nours={ours_t:?}\ntheirs={theirs_t:?}"
            ));
        }
    }
    assert!(disagreements.is_empty(), "disagreements:\n{}", disagreements.join("\n"));
}
