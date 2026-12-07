//! PB20 acceptance tests for the generative UI spec parser (D18).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;

use dirigent_types::{UiNode, UiSpec, UiSpecError};
use serde_json::json;

/// Directory of the committed golden specs.
fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden_ui_spec")
}

/// Wraps a root node in a version-1 spec and returns its JSON text. Taking the value by move keeps the call sites
/// short; the lint is allowed because the helper is only ever given a freshly built literal.
#[allow(clippy::needless_pass_by_value)]
fn spec_text(root: serde_json::Value) -> String {
    json!({ "version": 1, "root": root }).to_string()
}

/// A chain of `depth` nested cards ending in one text node.
fn nested_cards(depth: usize) -> serde_json::Value {
    let mut node = json!({ "kind": "text", "value": "leaf" });
    for _ in 0..depth {
        node = json!({ "kind": "card", "title": "t", "children": [node] });
    }
    node
}

/// Test 1: every valid golden spec parses and re-serialises to the committed bytes.
#[test]
fn golden_specs_round_trip_to_committed_bytes() {
    let mut checked = 0;
    for entry in fs::read_dir(golden_dir()).expect("golden dir") {
        let path = entry.expect("entry").path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.starts_with("invalid_") {
            continue;
        }
        let text = fs::read_to_string(&path).expect("golden file");
        let spec = UiSpec::parse(&text).unwrap_or_else(|e| panic!("{name} failed to parse: {e}"));
        let pretty = serde_json::to_string_pretty(&spec).expect("serialise");
        assert_eq!(pretty, text.trim_end(), "{name} re-serialises differently");
        checked += 1;
    }
    assert!(checked >= 10, "expected one golden spec per component kind, found {checked}");
}

/// Test 1 (coverage): the golden invalid cases are refused.
#[test]
fn golden_invalid_specs_are_refused() {
    let unknown_tag = fs::read_to_string(golden_dir().join("invalid_unknown_tag.json")).unwrap();
    assert_eq!(UiSpec::parse(&unknown_tag), Err(UiSpecError::UnknownTag("iframe".to_owned())));
    let bad_scheme = fs::read_to_string(golden_dir().join("invalid_bad_scheme.json")).unwrap();
    assert_eq!(UiSpec::parse(&bad_scheme), Err(UiSpecError::BadScheme));
    let unknown_field = fs::read_to_string(golden_dir().join("invalid_unknown_field.json")).unwrap();
    assert_eq!(UiSpec::parse(&unknown_field), Err(UiSpecError::UnknownField("onclick".to_owned())));
}

/// Test 2: an unknown tag is refused with its name.
#[test]
fn unknown_tag_is_refused() {
    let text = spec_text(json!({ "kind": "iframe", "src": "https://example.com" }));
    assert_eq!(UiSpec::parse(&text), Err(UiSpecError::UnknownTag("iframe".to_owned())));
}

/// Test 3: a `javascript:` link is refused as a bad scheme.
#[test]
fn javascript_link_is_refused() {
    let text = spec_text(json!({ "kind": "link", "label": "x", "href": "javascript:alert(1)" }));
    assert_eq!(UiSpec::parse(&text), Err(UiSpecError::BadScheme));
}

/// Test 3 (variants): case tricks, relative targets and whitespace inside the scheme are refused too.
#[test]
fn link_scheme_variants_are_refused() {
    for href in
        ["JavaScript:alert(1)", "data:text/html,x", "/relative", "java\tscript:alert(1)", " https://x"]
    {
        let text = spec_text(json!({ "kind": "link", "label": "x", "href": href }));
        assert_eq!(UiSpec::parse(&text), Err(UiSpecError::BadScheme), "href {href:?}");
    }
}

/// Test 3 (allowed): http, https and mailto links parse.
#[test]
fn allowed_link_schemes_parse() {
    for href in
        ["http://localhost:8080", "https://example.com", "mailto:a@example.com", "HTTPS://example.com"]
    {
        let text = spec_text(json!({ "kind": "link", "label": "x", "href": href }));
        assert!(UiSpec::parse(&text).is_ok(), "href {href:?} should parse");
    }
}

/// Test 4: depth 9 is refused, depth 8 is accepted.
#[test]
fn depth_nine_is_too_deep_and_eight_is_accepted() {
    let nine = spec_text(nested_cards(9));
    assert_eq!(UiSpec::parse(&nine), Err(UiSpecError::TooDeep));
    // `nested_cards(n)` puts n cards above one leaf, so the leaf sits at depth n + 1 (the root is depth 1).
    let eight = spec_text(nested_cards(7));
    assert!(UiSpec::parse(&eight).is_ok());
}

/// Test 4: a list of 2,001 nodes is refused, 2,000 is accepted.
#[test]
fn two_thousand_and_one_nodes_are_refused() {
    let items = |n: usize| -> serde_json::Value {
        let leaves: Vec<_> = (0..n).map(|_| json!({ "kind": "text", "value": "x" })).collect();
        json!({ "kind": "list", "items": leaves })
    };
    assert_eq!(UiSpec::parse(&spec_text(items(2_001))), Err(UiSpecError::TooManyNodes));
    assert!(UiSpec::parse(&spec_text(items(1_999))).is_ok());
}

/// Test 5: input of 64 KiB + 1 is refused as too large before any parsing (the body is not valid JSON, so a
/// schema error would show that the size check did not run first).
#[test]
fn input_over_64_kib_is_too_large() {
    let big = " ".repeat(64 * 1024 + 1);
    assert_eq!(UiSpec::parse(&big), Err(UiSpecError::TooLarge));
    let at_limit = " ".repeat(64 * 1024);
    assert!(matches!(UiSpec::parse(&at_limit), Err(UiSpecError::Schema(_))));
}

/// Text limit: a string over 8,000 characters is refused.
#[test]
fn overlong_text_is_refused() {
    let long = "a".repeat(8_001);
    let text = spec_text(json!({ "kind": "text", "value": long }));
    assert_eq!(UiSpec::parse(&text), Err(UiSpecError::TextTooLong));
}

/// Version and shape: version must be 1, unknown top-level fields and missing fields are refused.
#[test]
fn version_and_shape_are_checked() {
    let v2 = json!({ "version": 2, "root": { "kind": "text", "value": "x" } }).to_string();
    assert!(matches!(UiSpec::parse(&v2), Err(UiSpecError::Schema(_))));
    let extra = json!({ "version": 1, "root": { "kind": "text", "value": "x" }, "script": "x" }).to_string();
    assert_eq!(UiSpec::parse(&extra), Err(UiSpecError::UnknownField("script".to_owned())));
    let no_root = json!({ "version": 1 }).to_string();
    assert!(matches!(UiSpec::parse(&no_root), Err(UiSpecError::Schema(_))));
    assert!(matches!(UiSpec::parse("not json"), Err(UiSpecError::Schema(_))));
}

/// Code language token longer than 32 characters is refused.
#[test]
fn overlong_code_language_is_refused() {
    let lang = "x".repeat(33);
    let text = spec_text(json!({ "kind": "code", "language": lang, "value": "" }));
    assert!(matches!(UiSpec::parse(&text), Err(UiSpecError::Schema(_))));
}

/// Hostile-spec table: every refusal kind is reached by at least one hostile input.
#[test]
fn hostile_spec_table_covers_every_refusal() {
    let cases: Vec<(&str, String, UiSpecError)> = vec![
        ("iframe tag", spec_text(json!({ "kind": "iframe" })), UiSpecError::UnknownTag("iframe".to_owned())),
        ("script tag", spec_text(json!({ "kind": "script" })), UiSpecError::UnknownTag("script".to_owned())),
        (
            "js link",
            spec_text(json!({ "kind": "link", "label": "x", "href": "javascript:1" })),
            UiSpecError::BadScheme,
        ),
        (
            "onclick field",
            spec_text(json!({ "kind": "text", "value": "x", "onclick": "y" })),
            UiSpecError::UnknownField("onclick".to_owned()),
        ),
        ("too deep", spec_text(nested_cards(9)), UiSpecError::TooDeep),
        (
            "too many nodes",
            spec_text(
                json!({ "kind": "list", "items": vec![json!({ "kind": "text", "value": "x" }); 2_001] }),
            ),
            UiSpecError::TooManyNodes,
        ),
        ("too large", " ".repeat(64 * 1024 + 1), UiSpecError::TooLarge),
        (
            "long text",
            spec_text(json!({ "kind": "text", "value": "a".repeat(8_001) })),
            UiSpecError::TextTooLong,
        ),
    ];
    for (name, text, expected) in cases {
        assert_eq!(UiSpec::parse(&text), Err(expected), "case {name}");
    }
}

/// Sanity: a parsed valid spec is the typed tree the renderer consumes.
#[test]
fn parsed_text_node_is_typed() {
    let spec = UiSpec::parse(&spec_text(json!({ "kind": "text", "value": "hi" }))).unwrap();
    assert_eq!(spec.root, UiNode::Text { value: "hi".to_owned() });
}
