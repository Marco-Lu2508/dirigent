//! Acceptance tests of the three-way merge (task GIT4): hand fixtures, limits, storage rule and performance.

#![allow(clippy::expect_used, reason = "tests report fixture failures with expect messages")]

use std::path::PathBuf;

use dirigent_diff::merge3::{MergeError, MergeOptions, merge3};
use dirigent_types::merge::{ChunkKind, MergeModel};

/// Reads one fixture file of the merge triples.
fn fixture(case: &str, side: &str) -> String {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/merge/{case}.{side}.txt"));
    std::fs::read_to_string(&path).expect("fixture exists")
}

/// Merges one fixture triple with the default options.
fn merge_case(case: &str) -> MergeModel {
    merge3(&fixture(case, "base"), &fixture(case, "ours"), &fixture(case, "theirs"), &MergeOptions::default())
        .expect("fixture merges")
}

/// The kinds of the chunks of a model, in order.
fn kinds(model: &MergeModel) -> Vec<ChunkKind> {
    model.chunks.iter().map(|chunk| chunk.kind).collect()
}

#[test]
fn hand_cases_have_the_expected_chunk_kinds() {
    use ChunkKind::{Both, Conflict, OursOnly, Stable, TheirsOnly};
    assert_eq!(kinds(&merge_case("nonoverlap")), vec![Stable, OursOnly, Stable, TheirsOnly, Stable]);
    assert!(kinds(&merge_case("adjacent")).contains(&Conflict));
    assert_eq!(kinds(&merge_case("same_insert")), vec![Stable, Both, Stable]);
    assert!(kinds(&merge_case("delete_vs_edit")).contains(&Conflict));
    assert!(kinds(&merge_case("both_delete")).contains(&Both));
    assert!(!kinds(&merge_case("both_delete")).contains(&Conflict));
    assert_eq!(kinds(&merge_case("empty_base")), vec![Conflict]);
    assert_eq!(kinds(&merge_case("base_only")), vec![Stable]);
    assert_eq!(kinds(&merge_case("one_side_identical")), vec![Stable, TheirsOnly, Stable]);
    assert_eq!(kinds(&merge_case("no_trailing_newline")), vec![OursOnly, Stable, TheirsOnly]);
    assert_eq!(kinds(&merge_case("crlf")), vec![Stable, OursOnly, Stable, TheirsOnly]);
}

#[test]
fn both_chunk_keeps_shared_lines_in_ours_only() {
    let model = merge_case("same_insert");
    let both = model.chunks.iter().find(|c| c.kind == ChunkKind::Both).expect("a Both chunk");
    assert_eq!(both.ours, vec!["X\n".to_owned()]);
    assert!(both.theirs.is_empty(), "Both chunks keep their shared lines in ours only");
}

#[test]
fn crlf_lines_keep_their_terminators() {
    let model = merge_case("crlf");
    assert_eq!(model.chunks[1].ours, vec!["B\r\n".to_owned()]);
    assert_eq!(model.chunks[3].theirs, vec!["D\r\n".to_owned()]);
}

#[test]
fn no_trailing_newline_is_kept_on_the_last_line() {
    let model = merge_case("no_trailing_newline");
    assert_eq!(model.chunks[2].theirs, vec!["C".to_owned()]);
    assert_eq!(model.chunks[1].base, vec!["b\n".to_owned()]);
}

#[test]
fn too_large_at_one_line_over_the_limit() {
    let base = "x\n".repeat(10);
    let ours = "x\n".repeat(11);
    let at_limit = merge3(&base, &base, &base, &MergeOptions { max_lines: 10 });
    assert!(at_limit.is_ok());
    assert_eq!(merge3(&base, &ours, &base, &MergeOptions { max_lines: 10 }), Err(MergeError::TooLarge));
}

#[test]
fn nul_in_first_8_kib_is_binary() {
    let text = "abc\0def\n";
    assert_eq!(merge3(text, "a\n", "a\n", &MergeOptions::default()), Err(MergeError::Binary));
    assert_eq!(merge3("a\n", text, "a\n", &MergeOptions::default()), Err(MergeError::Binary));
}

#[test]
fn storage_rule_keeps_stable_chunks_base_only() {
    let mut big_base = String::new();
    let mut big_ours = String::new();
    let mut big_theirs = String::new();
    for i in 0..20_000 {
        let line = format!("line {i}\n");
        big_base.push_str(&line);
        if i == 5_000 {
            big_ours.push_str("OURS\n");
            big_theirs.push_str("THEIRS\n");
        } else if i == 15_000 {
            big_ours.push_str("OURS2\n");
            big_theirs.push_str("THEIRS2\n");
        } else {
            big_ours.push_str(&line);
            big_theirs.push_str(&line);
        }
    }
    let model = merge3(&big_base, &big_ours, &big_theirs, &MergeOptions::default()).expect("merges");
    let stable_ok = model
        .chunks
        .iter()
        .filter(|chunk| chunk.kind == ChunkKind::Stable)
        .all(|chunk| chunk.ours.is_empty() && chunk.theirs.is_empty());
    assert!(stable_ok, "stable chunks must keep only base lines");
    let bytes: usize = model
        .chunks
        .iter()
        .flat_map(|chunk| chunk.base.iter().chain(&chunk.ours).chain(&chunk.theirs))
        .map(String::len)
        .sum();
    let conflict_bytes = "OURS\nTHEIRS\nOURS2\nTHEIRS2\n".len();
    assert!(bytes * 10 <= big_base.len() * 12 + conflict_bytes * 10);
}

#[test]
fn three_20k_files_with_100_conflicts_merge_quickly() {
    let mut base = String::new();
    let mut ours = String::new();
    let mut theirs = String::new();
    for i in 0..20_000 {
        let line = format!("row {i}\n");
        base.push_str(&line);
        if i % 200 == 100 {
            ours.push_str("ours ");
            ours.push_str(&i.to_string());
            ours.push('\n');
            theirs.push_str("theirs ");
            theirs.push_str(&i.to_string());
            theirs.push('\n');
        } else {
            ours.push_str(&line);
            theirs.push_str(&line);
        }
    }
    let started = std::time::Instant::now();
    let model = merge3(&base, &ours, &theirs, &MergeOptions::default()).expect("merges");
    let elapsed = started.elapsed();
    let conflicts = model.chunks.iter().filter(|chunk| chunk.kind == ChunkKind::Conflict).count();
    assert_eq!(conflicts, 100);
    assert!(elapsed.as_secs_f64() < 3.0, "merge took {elapsed:?}");
}
