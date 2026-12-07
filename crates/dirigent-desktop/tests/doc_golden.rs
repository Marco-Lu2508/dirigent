//! Doc golden test (P5 PFM6 acceptance test 4): the first fenced json block of `docs/features/computer-use.md` must
//! equal `DesktopSettings::default()`. Renaming a key in the doc (or in the type) makes this fail.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::path::PathBuf;

use dirigent_types::media::DesktopSettings;

/// The text of the first fenced `json` block of a markdown file.
fn first_json_block(doc: &str) -> String {
    let start = doc.find("```json\n").expect("doc must contain a ```json block") + "```json\n".len();
    let end = doc[start..].find("```").expect("json block must be closed") + start;
    doc[start..end].to_owned()
}

#[test]
fn computer_use_settings_example_equals_the_default() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/features/computer-use.md");
    let doc = std::fs::read_to_string(&path).expect("docs/features/computer-use.md must exist");
    let from_doc: serde_json::Value =
        serde_json::from_str(&first_json_block(&doc)).expect("valid JSON in the doc");
    let default = serde_json::to_value(DesktopSettings::default()).expect("serialise the default");
    assert_eq!(
        from_doc, default,
        "the JSON example in computer-use.md must equal DesktopSettings::default()"
    );
}
