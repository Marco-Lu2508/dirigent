//! Parsers of the capability listings (P4 PB15): fixtures, and hostile input.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod capabilities_support;

use std::fmt::Write as _;

use capabilities_support::fixture;
use dirigent_drivers::capabilities::{
    MAX_CAPABILITIES, ParseError, clean_text, parse_acp, parse_hermes, parse_pi, valid_name,
};
use dirigent_types::CapabilityKind;

/// Rows of the fixture table, read independently of the parser: (name, source, enabled).
fn table_rows(text: &str) -> Vec<(String, String, bool)> {
    text.lines()
        .filter(|line| line.starts_with('│'))
        .map(|line| {
            let cells: Vec<&str> = line.trim_matches('│').split('│').map(str::trim).collect();
            (cells[0].to_owned(), cells[2].to_owned(), cells[4] == "enabled")
        })
        .collect()
}

#[test]
fn capabilities_hermes_fixture_matches_the_cli_table() {
    let text = fixture("hermes/list.txt");
    let parsed = parse_hermes(&text).expect("parse");
    let rows = table_rows(&text);
    assert_eq!(rows.len(), 7);
    assert_eq!(parsed.items.len(), rows.len());
    assert_eq!((parsed.skipped, parsed.truncated), (0, false));
    for (item, (name, source, enabled)) in parsed.items.iter().zip(&rows) {
        assert_eq!((&item.name, &item.source, item.enabled), (name, source, *enabled));
        assert_eq!((item.kind, item.version.as_deref()), (CapabilityKind::Skill, None));
    }
    let disabled: Vec<&str> = parsed.items.iter().filter(|c| !c.enabled).map(|c| c.name.as_str()).collect();
    assert_eq!(disabled, ["jupyter-live-kernel", "webhook-subscriptions"]);
}

#[test]
fn capabilities_pi_fixture_matches_the_cli_listing() {
    let parsed = parse_pi(&fixture("pi/list.txt")).expect("parse");
    let got: Vec<(&str, Option<&str>, &str)> =
        parsed.items.iter().map(|c| (c.name.as_str(), c.version.as_deref(), c.source.as_str())).collect();
    let home = "/home/user/.pi/agent";
    let expected = [
        (
            "npm:@earendil-works/pi-telemetry",
            None,
            format!("{home}/npm/node_modules/@earendil-works/pi-telemetry"),
        ),
        (
            "npm:pi-agent-extensions@1.4.2",
            Some("1.4.2"),
            format!("{home}/npm/node_modules/pi-agent-extensions"),
        ),
        (
            "git:github.com/example/pi-review-tools",
            None,
            format!("{home}/git/github.com/example/pi-review-tools"),
        ),
        ("./pi-local-theme", None, "/work/shared/pi-local-theme".to_owned()),
    ];
    assert_eq!(got.len(), expected.len());
    for (got, (name, version, source)) in got.iter().zip(&expected) {
        assert_eq!(got, &(*name, *version, source.as_str()));
    }
    assert!(parsed.items.iter().all(|c| c.enabled && c.kind == CapabilityKind::Package));
    assert_eq!(parse_pi(&fixture("pi/empty.txt")).expect("empty").items.len(), 0);
}

#[test]
fn capabilities_acp_metadata_fixture_and_shapes() {
    let parsed = parse_acp(&fixture("acp/session_new_meta.json")).expect("parse");
    let got: Vec<_> = parsed.items.iter().map(|c| (c.kind, c.name.as_str(), c.enabled)).collect();
    assert_eq!(
        got,
        [
            (CapabilityKind::Plugin, "git-tools", true),
            (CapabilityKind::Skill, "code-review", true),
            (CapabilityKind::Skill, "release-notes", false),
            (CapabilityKind::Prompt, "standup", true),
            (CapabilityKind::McpServer, "filesystem", true),
        ]
    );
    assert_eq!(parsed.items[2].version.as_deref(), Some("0.3.1"));
    assert_eq!(parsed.items[2].source, "pack:team");
    assert_eq!(parse_acp("{}").expect("none advertised").items.len(), 0);
    assert_eq!(parse_acp("not json"), Err(ParseError::NotJson));
    assert_eq!(parse_acp("[1]"), Err(ParseError::WrongShape));
    assert_eq!(parse_acp(r#"{"capabilities":{"skills":"x"}}"#), Err(ParseError::WrongShape));
    let bad =
        parse_acp(r#"{"capabilities":{"skills":[1,{"name":"../x"},{"name":"ok","enabled":"yes"},"fine"]}}"#)
            .expect("parse");
    assert_eq!((bad.items.len(), bad.skipped), (1, 3));
}

#[test]
fn capabilities_names_use_a_safe_charset() {
    for ok in ["plan", "npm:@scope/pkg@1.2.3", "./local", "a_b-c.d+e"] {
        assert!(valid_name(ok), "{ok}");
    }
    for bad in ["", "a b", "../etc", "a/../b", "-lead", "x\u{202e}y", "é", "a;rm", "a\nb", &"n".repeat(129)]
    {
        assert!(!valid_name(bad), "{bad:?}");
    }
}

#[test]
fn capabilities_ansi_and_control_bytes_are_removed() {
    assert_eq!(clean_text("\u{1b}[1;32mplan\u{1b}[0m\u{7}\u{0}x"), "planx");
    assert_eq!(clean_text("a\u{1b}]8;;http://x\u{7}link\u{1b}]8;;\u{1b}\\b"), "alinkb");
    let colored = "│ \u{1b}[36mplan\u{1b}[0m │ cat │ builtin │ builtin │ \u{1b}[32menabled\u{1b}[0m │";
    let header = "┃ Name ┃ Category ┃ Source ┃ Trust ┃ Status ┃";
    let parsed = parse_hermes(&format!("{header}\n{colored}\n")).expect("parse");
    assert_eq!(parsed.items.len(), 1);
    assert_eq!((parsed.items[0].name.as_str(), parsed.items[0].enabled), ("plan", true));
}

#[test]
fn capabilities_duplicate_and_hostile_rows_are_skipped() {
    let header = "┃ Name ┃ Category ┃ Source ┃ Trust ┃ Status ┃\n";
    let rows = "│ plan │ c │ builtin │ builtin │ enabled │\n│ plan │ c │ local │ local │ disabled │\n\
                │ ../x │ c │ local │ local │ enabled │\n│ odd │ c │ local │ local │ maybe │\n│ short │ c │\n";
    let parsed = parse_hermes(&format!("{header}{rows}")).expect("parse");
    assert_eq!(parsed.items.len(), 1);
    assert_eq!((parsed.items[0].source.as_str(), parsed.skipped), ("builtin", 4));
    let pi = parse_pi("User packages:\n  npm:a\n    /x\n  npm:a\n    /y\n  bad name\n    /z\n").expect("pi");
    assert_eq!((pi.items.len(), pi.skipped), (1, 2));
}

#[test]
fn capabilities_binary_and_huge_input_never_panic() {
    let binary: Vec<u8> = (0..=255u8).cycle().take(100_000).collect();
    let text = String::from_utf8_lossy(&binary);
    assert_eq!(parse_hermes(&text), Err(ParseError::NoTable));
    assert_eq!(parse_pi(&text), Err(ParseError::NoPackageList));
    assert_eq!(parse_acp(&text), Err(ParseError::NotJson));
    let long_line = format!("┃ Name ┃ Status ┃\n│ {} │ enabled │\n│ ok │ enabled │\n", "n".repeat(1_000_000));
    let parsed = parse_hermes(&long_line).expect("parse");
    assert_eq!((parsed.items.len(), parsed.skipped), (1, 1));
    let huge = "x".repeat(9 * 1024 * 1024);
    assert_eq!(parse_hermes(&huge), Err(ParseError::InputTooLarge));
    assert_eq!(parse_pi(&huge), Err(ParseError::InputTooLarge));
    assert_eq!(parse_acp(&huge), Err(ParseError::InputTooLarge));
}

#[test]
fn capabilities_one_hundred_thousand_lines_are_bounded() {
    let mut hermes = String::from("┃ Name ┃ Source ┃ Status ┃\n");
    let mut pi = String::from("User packages:\n");
    for i in 0..100_000 {
        writeln!(hermes, "│ skill-{i} │ local │ enabled │").unwrap();
        write!(pi, "  npm:p{i}\n    /d/{i}\n").unwrap();
    }
    for parsed in [parse_hermes(&hermes).expect("hermes"), parse_pi(&pi).expect("pi")] {
        assert_eq!(parsed.items.len(), MAX_CAPABILITIES);
        assert!(parsed.truncated);
    }
    let json = format!(
        r#"{{"capabilities":{{"skills":[{}]}}}}"#,
        (0..100_000).map(|i| format!("\"s{i}\"")).collect::<Vec<_>>().join(",")
    );
    let acp = parse_acp(&json).expect("acp");
    assert_eq!((acp.items.len(), acp.truncated), (MAX_CAPABILITIES, true));
}
