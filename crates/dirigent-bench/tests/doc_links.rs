//! Link and secret check of the three PFM6 docs (acceptance tests 2 and 3). The repo has no link checker in `just ci`, so
//! this test resolves every relative markdown link of the docs and greps them for key prefixes and private hostnames.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::path::{Path, PathBuf};

/// The three documents of P5 PFM6, relative to the repository root.
const DOCS: [&str; 3] =
    ["docs/features/voice.md", "docs/features/computer-use.md", "docs/security/sandbox-gate.md"];

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every `](target)` of a markdown text, without the fragment.
fn relative_targets(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find("](") {
        let after = &rest[open + 2..];
        let Some(close) = after.find(')') else { break };
        let target = &after[..close];
        rest = &after[close..];
        if target.contains("://")
            || target.starts_with('#')
            || target.starts_with("mailto:")
            || target.is_empty()
        {
            continue;
        }
        out.push(target.split('#').next().unwrap_or_default().to_owned());
    }
    out
}

#[test]
fn every_relative_link_of_the_three_docs_resolves() {
    for doc in DOCS {
        let path = repo().join(doc);
        let text = std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{doc}: {err}"));
        let dir = path.parent().unwrap_or(Path::new("."));
        for target in relative_targets(&text) {
            let resolved = dir.join(&target);
            assert!(resolved.exists(), "{doc}: link `{target}` does not resolve to {}", resolved.display());
        }
    }
}

#[test]
fn the_docs_contain_no_key_prefix_or_private_hostname() {
    // Built at run time so this file holds no key-shaped literal itself.
    let needles =
        [concat!("s", "k-").to_owned(), concat!("g", "sk_").to_owned(), concat!(".", "internal").to_owned()];
    for doc in DOCS {
        let text = std::fs::read_to_string(repo().join(doc)).unwrap_or_else(|err| panic!("{doc}: {err}"));
        for needle in &needles {
            assert!(!text.contains(needle.as_str()), "{doc} contains the forbidden fragment `{needle}`");
        }
    }
}
