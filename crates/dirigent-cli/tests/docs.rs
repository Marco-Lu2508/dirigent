//! Documentation tests (PI19 acceptance tests 2 and 3): the exit-code table of `docs/cli.md` matches `exit.rs`, and every
//! relative link of the new docs resolves to a file in the repository.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::path::{Path, PathBuf};

#[path = "../src/exit.rs"]
mod exit;

use exit::Exit;

/// The new docs whose links are checked.
const DOCS: [&str; 2] = ["docs/cli.md", "crates/dirigent-cli/README.md"];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The variant a row name of the exit table stands for, with its real number.
fn code_of(name: &str) -> Option<u8> {
    Some(match name {
        "Completed" => Exit::Completed as u8,
        "AgentError" => Exit::AgentError as u8,
        "Usage" => Exit::Usage as u8,
        "Unreachable" => Exit::Unreachable as u8,
        "PermissionDenied" => Exit::PermissionDenied as u8,
        _ => return None,
    })
}

/// Parses the exit-code table of `docs/cli.md`: rows of the form `| 0 | Completed | ... |`.
fn exit_table_rows(text: &str) -> Vec<(u8, String)> {
    text.lines()
        .filter_map(|line| {
            let cells: Vec<&str> = line.trim().trim_matches('|').split('|').map(str::trim).collect();
            if cells.len() < 3 {
                return None;
            }
            let code = cells[0].parse::<u8>().ok()?;
            Some((code, cells[1].to_owned()))
        })
        .collect()
}

#[test]
fn exit_table_in_docs_matches_exit_rs() {
    let text = std::fs::read_to_string(repo_root().join("docs/cli.md")).unwrap();
    let rows = exit_table_rows(&text);
    assert_eq!(rows.len(), 5, "expected five exit rows in docs/cli.md, got {rows:?}");
    for (code, name) in &rows {
        let real = code_of(name).unwrap_or_else(|| panic!("unknown exit name in docs: {name}"));
        assert_eq!(*code, real, "docs say {name} is {code}, exit.rs says {real}");
    }
}

/// Relative link targets (`](target)`) of a Markdown text, without anchors and without absolute URLs.
fn relative_links(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(pos) = rest.find("](") {
        rest = &rest[pos + 2..];
        let Some(end) = rest.find(')') else { break };
        let target = &rest[..end];
        let path = target.split('#').next().unwrap_or("");
        if !path.is_empty() && !path.contains("://") && !path.starts_with("mailto:") {
            out.push(path.to_owned());
        }
        rest = &rest[end..];
    }
    out
}

#[test]
fn relative_links_of_new_docs_resolve() {
    let root = repo_root();
    let mut checked = 0;
    for doc in DOCS {
        let path = root.join(doc);
        let text = std::fs::read_to_string(&path).unwrap();
        let dir = path.parent().unwrap().to_path_buf();
        for link in relative_links(&text) {
            checked += 1;
            assert!(dir.join(&link).exists(), "{doc}: broken link {link}");
        }
    }
    assert!(checked > 0, "no relative links were checked");
}

#[test]
fn link_extraction_skips_anchors_and_urls() {
    let links = relative_links("[a](x.md#sec) [b](https://e.org) [c](#top) [d](../y.md)");
    assert_eq!(links, vec!["x.md", "../y.md"]);
}
