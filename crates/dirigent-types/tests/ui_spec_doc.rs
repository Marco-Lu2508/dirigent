//! PB22 test 3: the tag table in `docs/user/ui-spec.md` equals the set of `UiNode` tags in `dirigent-types`.
//!
//! The match in [`tag_of`] has no wildcard arm, so a new `UiNode` variant stops this file compiling until the table
//! and the list below are updated.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use dirigent_types::{ChartKind, Tone, UiNode};

/// The tag of a node, as the serialised `kind` field spells it.
fn tag_of(node: &UiNode) -> &'static str {
    match node {
        UiNode::Card { .. } => "card",
        UiNode::Table { .. } => "table",
        UiNode::Chart { .. } => "chart",
        UiNode::List { .. } => "list",
        UiNode::Text { .. } => "text",
        UiNode::Code { .. } => "code",
        UiNode::Badge { .. } => "badge",
        UiNode::Link { .. } => "link",
    }
}

/// One node of every variant. Values do not matter; only the tag does.
fn one_of_each() -> Vec<UiNode> {
    vec![
        UiNode::Card { title: String::new(), children: Vec::new() },
        UiNode::Table { headers: Vec::new(), rows: Vec::new() },
        UiNode::Chart { chart: ChartKind::Bar, labels: Vec::new(), values: Vec::new() },
        UiNode::List { items: Vec::new() },
        UiNode::Text { value: String::new() },
        UiNode::Code { language: String::new(), value: String::new() },
        UiNode::Badge { label: String::new(), tone: Tone::Neutral },
        UiNode::Link { label: String::new(), href: String::new() },
    ]
}

/// Tags listed in the first column of the tag table: rows whose first cell is a backticked name.
fn documented_tags(markdown: &str) -> BTreeSet<String> {
    markdown
        .lines()
        .filter_map(|line| {
            let cell = line.strip_prefix('|')?.split('|').next()?.trim();
            let name = cell.strip_prefix('`')?.strip_suffix('`')?;
            Some(name.to_owned())
        })
        .collect()
}

#[test]
fn tag_table_equals_the_node_tags() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/user/ui-spec.md");
    let markdown = fs::read_to_string(&path).expect("ui-spec.md is readable");
    let documented = documented_tags(&markdown);
    let actual: BTreeSet<String> = one_of_each().iter().map(|n| tag_of(n).to_owned()).collect();
    assert_eq!(actual.len(), 8, "one node per variant is expected");
    assert_eq!(documented, actual, "tag table of docs/user/ui-spec.md differs from UiNode");
}

#[test]
fn every_tag_round_trips_through_serde() {
    for node in one_of_each() {
        let value = serde_json::to_value(&node).expect("node serialises");
        assert_eq!(value["kind"], tag_of(&node));
    }
}
