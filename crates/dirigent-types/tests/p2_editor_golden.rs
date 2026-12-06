//! Acceptance test 2 of ED2: the wire form of the editor, files and search types matches the committed golden files
//! in `tests/golden_editor/` byte for byte. Each golden file is `to_string_pretty` plus a final newline.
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
                check::<$ty>($file, include_str!(concat!("golden_editor/", $file)));
            }
        )*
    };
}

golden! {
    file_version: FileVersion => "file_version.json",
    file_kind: Vec<FileKind> => "file_kind.json",
    dir_entry: DirEntry => "dir_entry.json",
    editor_snapshot_lf: EditorSnapshot => "editor_snapshot_lf.json",
    editor_snapshot_crlf: EditorSnapshot => "editor_snapshot_crlf.json",
    highlight_span: HighlightSpan => "highlight_span.json",
    highlight_class: Vec<HighlightClass> => "highlight_class.json",
    file_match: FileMatch => "file_match.json",
    content_match: ContentMatch => "content_match.json",
    search_event: Vec<SearchEvent> => "search_event.json",
    search_options_default: SearchOptions => "search_options_default.json",
    files_settings_default: FilesSettings => "files_settings_default.json",
}

/// Every golden file of this directory must be named in the list above.
#[test]
fn every_golden_file_is_covered() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden_editor");
    let mut on_disk: Vec<String> = std::fs::read_dir(&dir)
        .expect("golden dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    on_disk.sort();
    let mut covered: Vec<String> = GOLDEN.iter().map(|s| (*s).to_owned()).collect();
    covered.sort();
    assert_eq!(on_disk, covered);
}
