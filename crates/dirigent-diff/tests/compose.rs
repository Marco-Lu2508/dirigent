//! Acceptance tests of the merge composer (task GIT4): choices, spans, markers and git parity on clean fixtures.

#![allow(clippy::expect_used, reason = "tests report fixture failures with expect messages")]

use std::path::PathBuf;
use std::process::Command;

use dirigent_diff::compose::{compose, conflict_markers, default_choices};
use dirigent_diff::lines::split_lines;
use dirigent_diff::merge3::{MergeOptions, merge3};
use dirigent_types::merge::{ChunkChoice, ChunkKind, MergeChunk, MergeModel};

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

/// A model with one conflict between `ours` and `theirs` lines, surrounded by stable lines.
fn one_conflict(ours: &[&str], theirs: &[&str]) -> MergeModel {
    let lines = |xs: &[&str]| xs.iter().map(|s| (*s).to_owned()).collect::<Vec<String>>();
    MergeModel {
        chunks: vec![
            MergeChunk { kind: ChunkKind::Stable, base: lines(&["top\n"]), ours: vec![], theirs: vec![] },
            MergeChunk {
                kind: ChunkKind::Conflict,
                base: lines(&["mid\n"]),
                ours: lines(ours),
                theirs: lines(theirs),
            },
            MergeChunk { kind: ChunkKind::Stable, base: lines(&["end\n"]), ours: vec![], theirs: vec![] },
        ],
    }
}

/// Composes a one-conflict model with the given choice for the conflict chunk.
fn choose(choice: ChunkChoice) -> String {
    let model = one_conflict(&["O\n"], &["T\n"]);
    compose(&model, &[ChunkChoice::Auto, choice, ChunkChoice::Auto]).text
}

#[test]
fn conflict_choices_give_the_expected_lines() {
    assert_eq!(choose(ChunkChoice::Ours), "top\nO\nend\n");
    assert_eq!(choose(ChunkChoice::Theirs), "top\nT\nend\n");
    assert_eq!(choose(ChunkChoice::OursThenTheirs), "top\nO\nT\nend\n");
    assert_eq!(choose(ChunkChoice::TheirsThenOurs), "top\nT\nO\nend\n");
    assert_eq!(choose(ChunkChoice::Base), "top\nmid\nend\n");
    assert_eq!(choose(ChunkChoice::Custom { text: "X\nY\n".to_owned() }), "top\nX\nY\nend\n");
}

#[test]
fn both_chunk_with_either_order_choice_emits_the_shared_lines_once() {
    let both = MergeChunk {
        kind: ChunkKind::Both,
        base: vec![],
        ours: vec!["X\n".to_owned()],
        theirs: vec![],
    };
    let model = MergeModel { chunks: vec![both] };
    for choice in [ChunkChoice::OursThenTheirs, ChunkChoice::TheirsThenOurs] {
        assert_eq!(compose(&model, &[choice]).text, "X\n", "a Both chunk is one change, never emitted twice");
    }
}

#[test]
fn stable_chunk_with_ours_gives_base_lines() {
    let model = one_conflict(&["O\n"], &["T\n"]);
    let text = compose(&model, &[ChunkChoice::Ours, ChunkChoice::Ours, ChunkChoice::Ours]).text;
    assert_eq!(text, "top\nO\nend\n");
}

#[test]
fn spans_partition_the_result_without_gaps() {
    let model = one_conflict(&["O\n", "O2\n"], &["T\n"]);
    let composed = compose(&model, &default_choices(&model));
    let mut expected_start = 0;
    for span in &composed.spans {
        assert_eq!(span.start_line, expected_start);
        expected_start = span.end_line;
    }
    assert_eq!(expected_start as usize, split_lines(&composed.text).len());
}

#[test]
fn unresolved_is_empty_after_every_conflict_has_a_choice() {
    let model = one_conflict(&["O\n"], &["T\n"]);
    assert_eq!(compose(&model, &default_choices(&model)).unresolved, vec![1]);
    let unresolved = compose(&model, &[ChunkChoice::Auto, ChunkChoice::Theirs, ChunkChoice::Auto]).unresolved;
    assert_eq!(unresolved, Vec::<u32>::new());
}

#[test]
fn conflict_markers_match_git_merge_file() {
    let model = one_conflict(&["O\n"], &["T\n"]);
    let text = conflict_markers(&model, ("ours", "base", "theirs"));
    assert_eq!(text, "top\n<<<<<<< ours\nO\n=======\nT\n>>>>>>> theirs\nend\n");
}

#[test]
fn no_newline_is_invented_when_a_chosen_side_lacks_one() {
    let model = one_conflict(&["O"], &["T\n"]);
    let text = compose(&model, &[ChunkChoice::Auto, ChunkChoice::Ours, ChunkChoice::Auto]).text;
    assert_eq!(text, "top\nOend\n");
}

#[test]
fn compose_default_equals_git_on_clean_fixtures() {
    if git_available().is_none() {
        return;
    }
    for case in ["nonoverlap", "same_insert", "both_delete", "crlf", "one_side_identical", "base_only"] {
        let model = merge_case(case);
        let composed = compose(&model, &default_choices(&model));
        assert!(composed.unresolved.is_empty(), "{case} should be clean");
        let git = git_merge_file(case);
        assert_eq!(composed.text, git, "fixture {case}");
    }
}

/// `Some(())` when git is installed; panics when it is missing and `DIRIGENT_REQUIRE_GIT` is set.
fn git_available() -> Option<()> {
    let present = Command::new("git").arg("--version").output().is_ok_and(|out| out.status.success());
    assert!(present || std::env::var_os("DIRIGENT_REQUIRE_GIT").is_none(), "git is required but missing");
    present.then_some(())
}

/// Runs `git merge-file -p` on a fixture triple and returns its stdout.
fn git_merge_file(case: &str) -> String {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/merge");
    let output = Command::new("git")
        .args(["merge-file", "-p"])
        .arg(dir.join(format!("{case}.ours.txt")))
        .arg(dir.join(format!("{case}.base.txt")))
        .arg(dir.join(format!("{case}.theirs.txt")))
        .output()
        .expect("git runs");
    assert!(output.status.success(), "git merge-file failed for {case}");
    String::from_utf8(output.stdout).expect("utf8")
}
