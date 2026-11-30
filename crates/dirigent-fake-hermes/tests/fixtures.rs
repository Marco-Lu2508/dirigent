//! Acceptance test H3-4: the fixture scanner from the task rules passes over every committed scenario and golden file.
//! Fixtures must not contain absolute home paths, e-mail addresses or key-like strings.

#![allow(clippy::expect_used)]

mod support;

use std::path::{Path, PathBuf};

/// Finds the first forbidden pattern in `text`, returning a short description, or `None` when the text is clean.
#[must_use]
pub fn scan(text: &str) -> Option<&'static str> {
    if text.contains("/home/")
        || text.contains("/Users/")
        || text.contains("/opt/data")
        || text.contains("C:\\")
    {
        return Some("absolute home path");
    }
    if has_email(text) {
        return Some("e-mail address");
    }
    if has_key_like(text) {
        return Some("key-like string");
    }
    None
}

/// `local@domain.tld` shape: an `@` with a dotted domain on the right and a word character on the left.
fn has_email(text: &str) -> bool {
    text.match_indices('@').any(|(at, _)| {
        let left = text[..at]
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_alphanumeric() || "._%+-".contains(*c))
            .count();
        let right: String = text[at + 1..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-')
            .collect();
        left > 0 && right.contains('.') && right.rsplit('.').next().is_some_and(|tld| tld.len() >= 2)
    })
}

/// Common key prefixes: AWS access keys, GitHub tokens, OpenAI-style keys and PEM blocks.
fn has_key_like(text: &str) -> bool {
    if text.contains("-----BEGIN") && text.contains("PRIVATE KEY") {
        return true;
    }
    ["AKIA", "ghp_", "github_pat_", "sk-", "xoxb-"].iter().any(|prefix| {
        text.match_indices(prefix).any(|(at, _)| {
            text[at + prefix.len()..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                .count()
                >= 20
        })
    })
}

/// Every regular file under `dir`, non-recursive (fixtures live directly in these folders).
fn files_in(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .expect("fixture dir")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect()
}

/// The committed fixtures: every scenario file and every golden file of the fake agent crate.
fn fixtures() -> Vec<PathBuf> {
    let mut all = Vec::new();
    for dir in support::committed_fixture_dirs() {
        all.extend(files_in(&dir));
    }
    all
}

#[test]
fn h3_4_committed_fixtures_pass_the_scanner() {
    let files = fixtures();
    assert!(files.len() >= 16, "expected scenarios and goldens, found {}", files.len());
    for path in files {
        let text = std::fs::read_to_string(&path).expect("read fixture");
        assert_eq!(scan(&text), None, "fixture {} failed the scanner", path.display());
    }
}

#[test]
fn scanner_flags_each_forbidden_pattern() {
    assert_eq!(scan("cwd /home/alice/project"), Some("absolute home path"));
    assert_eq!(scan("mail alice@example.com"), Some("e-mail address"));
    assert_eq!(scan("token sk-abcdefghijklmnopqrstuvwxyz"), Some("key-like string"));
    assert_eq!(scan("plain text only"), None);
}
