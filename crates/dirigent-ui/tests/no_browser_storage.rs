//! The UI keeps no state in the browser: no `localStorage`, `sessionStorage`, `IndexedDB` or cookies. Every setting
//! lives on the server and reaches the page through `SETTINGS_GET`, `SETTINGS_UPDATE` and `SettingsChanged`.
//!
//! The check scans the UI sources for the storage APIs by name. It is a text check, so it also catches a call that
//! is hidden behind a helper, and it fails on a comment that names the API as well, which keeps the rule simple.

use std::fs;
use std::path::{Path, PathBuf};

/// Storage APIs the UI must not use. Both the Rust (`local_storage`) and the JavaScript (`localStorage`) spellings
/// are listed, because the sources reach them through `web_sys` and through `js_sys::eval`-style strings alike.
const FORBIDDEN: &[&str] = &[
    "local_storage",
    "localStorage",
    "session_storage",
    "sessionStorage",
    "indexedDB",
    "IndexedDB",
    "document.cookie",
    "set_cookie",
];

/// Every `.rs` file under `dir`, recursively, in a stable order.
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

/// Lines of `source` that mention a forbidden API, as `file:line: text` for the failure message.
fn violations(path: &Path, source: &str) -> Vec<String> {
    source
        .lines()
        .enumerate()
        .filter(|(_, line)| FORBIDDEN.iter().any(|api| line.contains(api)))
        .map(|(index, line)| format!("{}:{}: {}", path.display(), index + 1, line.trim()))
        .collect()
}

#[test]
fn ui_sources_never_touch_browser_storage() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let sources = rust_sources(&src);
    assert!(!sources.is_empty(), "no sources found under {}", src.display());
    let mut found = Vec::new();
    for path in &sources {
        let source =
            fs::read_to_string(path).unwrap_or_else(|err| panic!("cannot read {}: {err}", path.display()));
        found.extend(violations(path, &source));
    }
    assert!(
        found.is_empty(),
        "browser storage used in the UI; state belongs on the server:\n{}",
        found.join("\n")
    );
}

#[test]
fn the_scanner_flags_each_forbidden_api() {
    for api in FORBIDDEN {
        let line = format!("let store = window().{api}();");
        assert_eq!(violations(Path::new("probe.rs"), &line).len(), 1, "{api} not flagged");
    }
}

#[test]
fn the_scanner_passes_ordinary_state_code() {
    let clean = "let settings = use_context::<Ctx>(); // state comes from the server\n";
    assert_eq!(violations(Path::new("probe.rs"), clean), Vec::<String>::new());
}
