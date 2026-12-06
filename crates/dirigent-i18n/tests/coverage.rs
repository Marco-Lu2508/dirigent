//! Coverage of the bundled catalogues (PFL2, ADR 0005 rule D3).
//!
//! Every key of `en.toml` must be present in each of the nine other languages, no language may carry a key
//! that `en` lacks, and placeholders (`{name}`) must match between languages. A failure lists every problem,
//! each naming the language file and the key.

use std::collections::{BTreeMap, BTreeSet};

/// Name of the table that holds the review status of each key (ADR 0005, D4). It is not a message.
const STATUS_TABLE: &str = "status";

/// The bundled catalogue files, the same set the crate embeds (ADR 0005, D1). English comes first.
const FILES: [(&str, &str); 10] = [
    ("en", include_str!("../locales/en.toml")),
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

/// The flat message map of one file: every key except the status table. Non-string values are rejected.
fn messages(tag: &str, table: &toml::Table) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (key, value) in table {
        if key == STATUS_TABLE {
            continue;
        }
        let text = value.as_str().unwrap_or_else(|| panic!("{tag}.toml: key {key} is not a string"));
        out.insert(key.clone(), text.to_owned());
    }
    out
}

/// The set of `{name}` placeholders in a message. A brace group counts only when it holds identifier characters.
fn placeholders(text: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            break;
        };
        let name = &after[..close];
        if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            names.insert(name.to_owned());
        }
        rest = &after[close + 1..];
    }
    names
}

/// Loads every bundled file as (tag, messages), English first.
fn load_all() -> Vec<(&'static str, BTreeMap<String, String>)> {
    FILES.iter().map(|(tag, source)| (*tag, messages(tag, &parse(tag, source)))).collect()
}

/// Panics with every problem listed, one per line, unless there are none.
fn assert_no_problems(problems: &[String]) {
    assert!(
        problems.is_empty(),
        "catalogue coverage failed ({} problem(s)):\n{}",
        problems.len(),
        problems.join("\n")
    );
}

#[test]
fn coverage_every_english_key_is_present_in_every_language() {
    let all = load_all();
    let english = &all[0].1;
    let mut problems = Vec::new();
    for (tag, map) in all.iter().skip(1) {
        for key in english.keys() {
            if !map.contains_key(key) {
                problems.push(format!("language {tag} ({tag}.toml) lacks key {key}"));
            }
        }
    }
    assert_no_problems(&problems);
}

#[test]
fn coverage_no_language_carries_a_key_that_english_lacks() {
    let all = load_all();
    let english = &all[0].1;
    let mut problems = Vec::new();
    for (tag, map) in all.iter().skip(1) {
        for key in map.keys() {
            if !english.contains_key(key) {
                problems.push(format!(
                    "language {tag} ({tag}.toml) has unknown key {key} that en.toml does not define"
                ));
            }
        }
    }
    assert_no_problems(&problems);
}

#[test]
fn coverage_placeholders_match_english_in_every_language() {
    let all = load_all();
    let english = &all[0].1;
    let mut problems = Vec::new();
    for (tag, map) in all.iter().skip(1) {
        for (key, en_text) in english {
            let Some(text) = map.get(key) else {
                continue; // Reported by coverage_every_english_key_is_present_in_every_language.
            };
            let want = placeholders(en_text);
            let got = placeholders(text);
            if want != got {
                problems.push(format!(
                    "language {tag} ({tag}.toml) key {key}: placeholders {got:?} differ from en {want:?}"
                ));
            }
        }
    }
    assert_no_problems(&problems);
}

#[test]
fn coverage_placeholder_helper_reads_names_only() {
    let names = placeholders("{count} files in {dir}, literal {} and {bad name}");
    assert_eq!(names, BTreeSet::from(["count".to_owned(), "dir".to_owned()]));
}
