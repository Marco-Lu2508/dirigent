//! Review status of the bundled catalogues (PFL2, ADR 0005 rule D4).
//!
//! Every non-English key carries a `[status]` entry whose value is `draft` or `reviewed`, and the status table
//! names no key that the message table lacks. With `DIRIGENT_RELEASE=1` (release tag check) any `draft` fails.

use std::collections::BTreeMap;

/// Name of the table that holds the review status of each key (ADR 0005, D4).
const STATUS_TABLE: &str = "status";

/// Environment variable that turns on the release check: a release refuses machine drafts.
const RELEASE_VARIABLE: &str = "DIRIGENT_RELEASE";

/// The non-English catalogue files (ADR 0005, D1). English is the source of truth and has no status table.
const FILES: [(&str, &str); 9] = [
    ("de", include_str!("../locales/de.toml")),
    ("es", include_str!("../locales/es.toml")),
    ("fr", include_str!("../locales/fr.toml")),
    ("pt", include_str!("../locales/pt.toml")),
    ("ja", include_str!("../locales/ja.toml")),
    ("ko", include_str!("../locales/ko.toml")),
    ("zh-Hans", include_str!("../locales/zh-Hans.toml")),
    ("zh-Hant", include_str!("../locales/zh-Hant.toml")),
    ("ar", include_str!("../locales/ar.toml")),
];

/// Parses one bundled file, panicking with its tag when it is not valid TOML.
fn parse(tag: &str, source: &str) -> toml::Table {
    toml::from_str(source).unwrap_or_else(|err| panic!("{tag}.toml does not parse as TOML: {err}"))
}

/// Keys of the message table (everything except the status table).
fn message_keys(table: &toml::Table) -> Vec<String> {
    table.keys().filter(|k| *k != STATUS_TABLE).cloned().collect()
}

/// The status table of one file, key to value. Panics when the table is missing or a value is not a string.
fn statuses(tag: &str, table: &toml::Table) -> BTreeMap<String, String> {
    let status = table
        .get(STATUS_TABLE)
        .unwrap_or_else(|| panic!("{tag}.toml has no [status] table"))
        .as_table()
        .unwrap_or_else(|| panic!("{tag}.toml: [status] is not a table"));
    status
        .iter()
        .map(|(key, value)| {
            let text =
                value.as_str().unwrap_or_else(|| panic!("{tag}.toml: status of {key} is not a string"));
            (key.clone(), text.to_owned())
        })
        .collect()
}

#[test]
fn status_every_non_english_key_has_a_valid_marker() {
    let mut problems = Vec::new();
    for (tag, source) in FILES {
        let table = parse(tag, source);
        let keys = message_keys(&table);
        let marks = statuses(tag, &table);
        for key in &keys {
            match marks.get(key).map(String::as_str) {
                Some("draft" | "reviewed") => {}
                Some(other) => problems.push(format!(
                    "language {tag} ({tag}.toml) key {key}: status \"{other}\" is not draft or reviewed"
                )),
                None => problems.push(format!("language {tag} ({tag}.toml) key {key} has no [status] entry")),
            }
        }
        for key in marks.keys() {
            if !keys.contains(key) {
                problems.push(format!(
                    "language {tag} ({tag}.toml) has a [status] entry for {key}, which is not a message key"
                ));
            }
        }
    }
    assert!(
        problems.is_empty(),
        "status markers failed ({} problem(s)):\n{}",
        problems.len(),
        problems.join("\n")
    );
}

#[test]
fn status_release_build_refuses_draft_translations() {
    if std::env::var(RELEASE_VARIABLE).as_deref() != Ok("1") {
        return; // Not a release check: drafts are allowed during development.
    }
    let mut drafts = Vec::new();
    for (tag, source) in FILES {
        for (key, mark) in statuses(tag, &parse(tag, source)) {
            if mark == "draft" {
                drafts.push(format!("language {tag} ({tag}.toml) key {key} is still draft"));
            }
        }
    }
    assert!(
        drafts.is_empty(),
        "{RELEASE_VARIABLE}=1 refuses draft translations ({} remaining):\n{}",
        drafts.len(),
        drafts.join("\n")
    );
}
