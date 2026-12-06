//! The files browser sources must place raw HTML in one place only: the sanitised Markdown of `preview_markdown`. The
//! check is a text scan of every `src/files/**/*.rs` file, so a call hidden behind a helper is also caught. It fails on
//! a second use, a use in another file, and on browser storage or `eval`.

use std::fs;
use std::path::{Path, PathBuf};

/// Calls that would bypass Leptos escaping or store state in the browser.
const FORBIDDEN: &[&str] = &["localStorage", "sessionStorage", "eval("];

/// The one file and the one count of `inner_html` in code (not in comments) that the files browser may use.
const INNER_HTML_FILE: &str = "preview_markdown.rs";
const INNER_HTML_COUNT: usize = 1;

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

/// Code lines of `source`: every line whose trimmed text does not start with `//`.
fn code_lines(source: &str) -> impl Iterator<Item = (usize, &str)> {
    source.lines().enumerate().filter(|(_, line)| !line.trim_start().starts_with("//"))
}

#[test]
fn files_sources_use_raw_html_in_one_place_only() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("files");
    let files = rust_sources(&root);
    assert!(!files.is_empty(), "no sources found under {}", root.display());
    let mut violations = Vec::new();
    let mut inner_html_uses = 0;
    for file in &files {
        let source =
            fs::read_to_string(file).unwrap_or_else(|err| panic!("cannot read {}: {err}", file.display()));
        let name = file.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        for (number, line) in code_lines(&source) {
            for word in FORBIDDEN {
                if line.contains(word) {
                    violations.push(format!("{}:{}: {word}", file.display(), number + 1));
                }
            }
            if line.contains("inner_html") {
                if name == INNER_HTML_FILE {
                    inner_html_uses += 1;
                } else {
                    violations.push(format!("{}:{}: inner_html", file.display(), number + 1));
                }
            }
        }
    }
    assert_eq!(inner_html_uses, INNER_HTML_COUNT, "inner_html uses in {INNER_HTML_FILE}");
    assert!(violations.is_empty(), "forbidden calls in the files browser:\n{}", violations.join("\n"));
}

/// The scan itself must see a hidden use: a line that is code and names `inner_html` is counted, a comment is not.
#[test]
fn the_scan_counts_code_and_skips_comments() {
    let sample = "// inner_html in a comment\n    el.set_inner_html(x);\n";
    let hits: Vec<_> = code_lines(sample).filter(|(_, l)| l.contains("inner_html")).collect();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].0, 1);
}
