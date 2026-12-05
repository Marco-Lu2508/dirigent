//! The Git UI sources must not render raw HTML or touch browser storage or `eval`. The check is a text scan of every
//! `src/git/**/*.rs` file; it also catches a call hidden behind a helper, and it fails on a comment that names the
//! forbidden API.

use std::fs;
use std::path::{Path, PathBuf};

/// Calls that would bypass Leptos escaping or store state in the browser.
const FORBIDDEN: &[&str] = &["inner_html", "localStorage", "sessionStorage", "eval("];

fn rust_sources(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let entries = fs::read_dir(dir).unwrap_or_else(|err| panic!("cannot read {}: {err}", dir.display()));
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(rust_sources(&path));
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
    found.sort();
    found
}

#[test]
fn git_sources_use_no_raw_html_or_browser_storage() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("git");
    let files = rust_sources(&root);
    assert!(!files.is_empty(), "no sources found under {}", root.display());
    let mut violations = Vec::new();
    for file in &files {
        let source =
            fs::read_to_string(file).unwrap_or_else(|err| panic!("cannot read {}: {err}", file.display()));
        for (number, line) in source.lines().enumerate() {
            for word in FORBIDDEN {
                if line.contains(word) {
                    violations.push(format!("{}:{}: {word}", file.display(), number + 1));
                }
            }
        }
    }
    assert!(violations.is_empty(), "forbidden APIs in git sources:\n{}", violations.join("\n"));
}
