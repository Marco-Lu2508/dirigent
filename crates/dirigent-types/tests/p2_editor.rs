//! Acceptance tests 1, 3 and 5 of ED2 (P2 editor plan, `## ED2`): round trips of the new types, the `WorkspacePath`
//! rules, and the `files` settings validation. Golden files are checked in `p2_editor_golden.rs`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fmt::Debug;

use dirigent_types::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Serialises `value`, decodes it again and checks that the result is equal.
fn round_trip<T>(value: &T)
where
    T: Serialize + DeserializeOwned + PartialEq + Debug,
{
    let text = serde_json::to_string(value).expect("serialise");
    let back: T = serde_json::from_str(&text).expect("decode");
    assert_eq!(&back, value, "round trip of {text}");
}

fn version() -> FileVersion {
    FileVersion { size: 12, modified_ms: 1_700_000_000_000, sha256_hex: "abc123".to_owned() }
}

fn path(s: &str) -> WorkspacePath {
    WorkspacePath::new(s).expect("valid path")
}

#[test]
fn every_new_type_round_trips() {
    round_trip(&version());
    for kind in [
        FileKind::Text,
        FileKind::Markdown,
        FileKind::Image,
        FileKind::Pdf,
        FileKind::Office,
        FileKind::Binary,
        FileKind::TooLarge,
    ] {
        round_trip(&kind);
    }
    round_trip(&DirEntry {
        name: "main.rs".to_owned(),
        path: path("src/main.rs"),
        is_dir: false,
        size: 42,
        kind: FileKind::Text,
        ignored: false,
    });
    round_trip(&FilesSettings { office_converter: Some("/usr/bin/conv".to_owned()) });
    round_trip(&EditorSnapshot {
        text_lines: 3,
        version: version(),
        line_ending: LineEnding::Crlf,
        bom: true,
    });
    round_trip(&LineEnding::Lf);
    round_trip(&HighlightSpan { line: 0, start_col: 0, end_col: 2, class: HighlightClass::Keyword });
    for class in [
        HighlightClass::Keyword,
        HighlightClass::String,
        HighlightClass::Comment,
        HighlightClass::Number,
        HighlightClass::Type,
        HighlightClass::Function,
        HighlightClass::Punct,
        HighlightClass::Plain,
    ] {
        round_trip(&class);
    }
    round_trip(&FileMatch { path: path("a.rs"), score: 900, match_ranges: vec![(0, 2)] });
    round_trip(&ContentMatch {
        path: path("a.rs"),
        line: 4,
        col: 3,
        preview: "fn main() {}".to_owned(),
        ranges: vec![(3, 7)],
    });
    round_trip(&SearchEvent::Batch { matches: Vec::new() });
    round_trip(&SearchEvent::Progress { scanned: 10, total: 100 });
    round_trip(&SearchEvent::Done { truncated: false, elapsed_ms: 42 });
    round_trip(&SearchEvent::Failed { message: "boom".to_owned() });
    round_trip(&SearchOptions::default());
    round_trip(&GlobalEvent::Search {
        search_id: "s1".to_owned(),
        event: SearchEvent::Progress { scanned: 1, total: 2 },
    });
}

#[test]
fn workspace_path_rejects_unsafe_forms() {
    for bad in ["", "/a", "a/../b", "./a", "a\\b", "C:/x", "a\u{0}b", "a/./b", "a//b", "a/"] {
        assert!(WorkspacePath::new(bad).is_err(), "accepted {bad:?}");
    }
}

#[test]
fn workspace_path_accepts_plain_and_unicode_paths() {
    assert_eq!(path("a/b.txt").as_str(), "a/b.txt");
    assert_eq!(path("dir with space/ü.md").as_str(), "dir with space/ü.md");
}

#[test]
fn workspace_path_deserialisation_is_validated() {
    assert!(serde_json::from_str::<WorkspacePath>("\"../etc\"").is_err());
    let ok: WorkspacePath = serde_json::from_str("\"a/b\"").expect("valid");
    assert_eq!(ok, path("a/b"));
}

#[test]
fn settings_without_files_key_take_the_default() {
    let settings = Settings::default();
    let mut value = serde_json::to_value(&settings).expect("to value");
    value.as_object_mut().expect("object").remove("files");
    let decoded: Settings = serde_json::from_value(value).expect("decode without files");
    assert_eq!(decoded.files, FilesSettings::default());
}

#[test]
fn files_settings_validation_bounds() {
    let with = |converter: &str| {
        let mut s = Settings::default();
        s.files.office_converter = Some(converter.to_owned());
        s.validate()
    };
    assert!(with("relative/conv").is_err());
    let long = format!("/{}", "a".repeat(4096));
    assert!(with(&long).is_err(), "4097 characters must be refused");
    let max = format!("/{}", "a".repeat(4095));
    assert!(with(&max).is_ok(), "4096 characters must be accepted");
    assert!(Settings::default().validate().is_ok());
}

#[test]
fn search_options_defaults_match_the_contract() {
    let d = SearchOptions::default();
    assert_eq!(d.max_file_bytes, 2_097_152);
    assert_eq!(d.max_results, 10_000);
    assert!(!d.regex && !d.case_sensitive && !d.whole_word);
    assert!(d.include.is_empty() && d.exclude.is_empty());
}
