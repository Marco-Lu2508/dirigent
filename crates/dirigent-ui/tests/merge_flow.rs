//! Merge flow on a fixture: `merge3` on three literal strings, then `compose` with the choices the editor makes.
//!
//! `dirigent-ui` is a binary crate, so the editor state itself is covered by the unit tests in
//! `src/git/merge/state.rs`; this test checks the same flow through the public `dirigent-diff` API.

use dirigent_diff::compose::{compose, conflict_markers, default_choices};
use dirigent_diff::merge3::{MergeOptions, merge3};
use dirigent_types::merge::{ChunkChoice, ChunkKind, MergeModel};

const BASE: &str = "one\ntwo\nthree\nfour\nfive\n";
const OURS: &str = "ONE\ntwo\nthree\nFOUR-OURS\nfive\n";
const THEIRS: &str = "one\ntwo\nthree\nFOUR-THEIRS\nfive\nsix\n";

/// The model of the fixture merge.
fn fixture() -> MergeModel {
    let Ok(model) = merge3(BASE, OURS, THEIRS, &MergeOptions::default()) else {
        panic!("fixture merges");
    };
    model
}

/// Indices of the conflict chunks of a model.
fn conflicts(model: &MergeModel) -> Vec<usize> {
    model.chunks.iter().enumerate().filter(|(_, c)| c.kind == ChunkKind::Conflict).map(|(i, _)| i).collect()
}

#[test]
fn fixture_has_a_conflict_and_non_conflicting_changes() {
    let model = fixture();
    assert!(!conflicts(&model).is_empty(), "the fixture has a conflict: {:?}", model.chunks);
    let kinds: Vec<ChunkKind> = model.chunks.iter().map(|c| c.kind).collect();
    assert!(kinds.contains(&ChunkKind::OursOnly), "ours changed line 1: {kinds:?}");
    assert!(kinds.contains(&ChunkKind::TheirsOnly), "theirs appended a line: {kinds:?}");
}

#[test]
fn automatic_composition_keeps_markers_for_the_conflict() {
    let model = fixture();
    let composed = compose(&model, &default_choices(&model));
    assert_eq!(
        composed.unresolved,
        conflicts(&model).iter().map(|&i| u32::try_from(i).unwrap_or(u32::MAX)).collect::<Vec<_>>()
    );
    assert!(composed.text.contains("<<<<<<< ours\n"), "{}", composed.text);
    assert!(composed.text.contains("=======\n"), "{}", composed.text);
    assert!(composed.text.contains(">>>>>>> theirs\n"), "{}", composed.text);
    assert!(
        composed.text.starts_with("ONE\n"),
        "the non-conflicting ours change is applied: {}",
        composed.text
    );
}

#[test]
fn choosing_ours_and_theirs_resolves_the_conflict() {
    let model = fixture();
    let mut choices = default_choices(&model);
    for &index in &conflicts(&model) {
        choices[index] = ChunkChoice::Ours;
    }
    let ours = compose(&model, &choices);
    // Theirs' appended `six` is a separate TheirsOnly chunk, so it stays whatever the conflict takes.
    assert_eq!(ours.text, "ONE\ntwo\nthree\nFOUR-OURS\nfive\nsix\n");
    assert!(ours.unresolved.is_empty(), "{:?}", ours.unresolved);

    for &index in &conflicts(&model) {
        choices[index] = ChunkChoice::Theirs;
    }
    let theirs = compose(&model, &choices);
    assert_eq!(theirs.text, "ONE\ntwo\nthree\nFOUR-THEIRS\nfive\nsix\n");
    assert!(theirs.unresolved.is_empty(), "{:?}", theirs.unresolved);
}

#[test]
fn conflict_markers_match_the_automatic_composition() {
    let model = fixture();
    let markers = conflict_markers(&model, ("ours", "base", "theirs"));
    assert_eq!(markers, compose(&model, &default_choices(&model)).text);
}
