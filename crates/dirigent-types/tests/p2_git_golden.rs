//! Acceptance test 2 of GIT0 (P2 plan part 3): the wire form of the git types matches committed golden files byte for
//! byte. Golden files live in `tests/golden_git/`; the type list below must name every file there.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fmt::Debug;
use std::path::Path;

use dirigent_types::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Decodes `text` into `T`, re-serialises it pretty-printed with a final newline and compares the bytes.
fn check<T>(file: &str, text: &str)
where
    T: Serialize + DeserializeOwned + Debug,
{
    let value: T = serde_json::from_str(text).unwrap_or_else(|e| panic!("{file}: {e}"));
    let mut expected = serde_json::to_string_pretty(&value).unwrap();
    expected.push('\n');
    assert_eq!(text, expected, "{file} does not re-serialise byte for byte");
}

macro_rules! golden {
    ($($test:ident: $ty:ty => $file:literal,)*) => {
        /// Every golden file that the tests below cover.
        const GOLDEN: &[&str] = &[$($file),*];

        $(
            #[test]
            fn $test() {
                check::<$ty>($file, include_str!(concat!("golden_git/", $file)));
            }
        )*
    };
}

golden! {
    file_diff: Vec<FileDiff> => "file_diff.json",
    diff_files: DiffFiles => "diff_files.json",
    merge_model: MergeModel => "merge_model.json",
    chunk_choice: Vec<ChunkChoice> => "chunk_choice.json",
    conflict_model: Vec<ConflictModel> => "conflict_model.json",
    repo_status: RepoStatus => "repo_status.json",
    git_event_changed: GitEvent => "git_event_changed.json",
    diff_scope: Vec<DiffScope> => "diff_scope.json",
    blob_rev: Vec<BlobRev> => "blob_rev.json",
    git_settings: GitSettings => "git_settings.json",
}

/// The golden files of the protocol crate are checked in `dirigent-protocol`; this list names the type-crate ones.
#[test]
fn every_golden_file_is_covered() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden_git");
    let mut on_disk: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| Path::new(name).extension().is_some_and(|ext| ext == "json"))
        .collect();
    on_disk.sort();
    let mut listed: Vec<String> = GOLDEN.iter().map(|name| (*name).to_owned()).collect();
    listed.sort();
    assert_eq!(on_disk, listed);
}
