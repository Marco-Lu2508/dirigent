//! CAT-16 spec test 5: the `catalog-live` recipe exists, and `just ci` does not run it.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, missing_docs)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Recipe name -> dependencies, read from the header lines of the justfile (`name args: dep dep`).
fn recipes() -> BTreeMap<String, Vec<String>> {
    let text = std::fs::read_to_string(root().join("justfile")).expect("justfile");
    let mut out = BTreeMap::new();
    for line in text.lines().filter(|l| !l.starts_with([' ', '\t', '#']) && !l.contains(":=")) {
        let Some((head, deps)) = line.split_once(':') else { continue };
        let Some(name) = head.split_whitespace().next() else { continue };
        out.insert(name.to_owned(), deps.split_whitespace().map(str::to_owned).collect());
    }
    out
}

/// Every recipe `name` pulls in, itself included.
fn closure(recipes: &BTreeMap<String, Vec<String>>, name: &str) -> Vec<String> {
    let mut seen = vec![name.to_owned()];
    let mut next = vec![name.to_owned()];
    while let Some(current) = next.pop() {
        for dep in recipes.get(&current).into_iter().flatten() {
            if !seen.contains(dep) {
                seen.push(dep.clone());
                next.push(dep.clone());
            }
        }
    }
    seen
}

#[test]
fn catalog_live_is_a_recipe_that_ci_does_not_depend_on() {
    let recipes = recipes();
    assert!(recipes.contains_key("catalog-live"), "the justfile has no `catalog-live` recipe: {recipes:?}");
    let ci = closure(&recipes, "ci");
    assert!(ci.contains(&"test".to_owned()), "ci runs the tests: {ci:?}");
    assert!(!ci.contains(&"catalog-live".to_owned()), "`just ci` must not run catalog-live: {ci:?}");
}

/// With `just` installed, ask it: `--list` shows the recipe and a dry run of `ci` never mentions it.
#[test]
fn just_lists_catalog_live_and_a_dry_run_of_ci_skips_it() {
    let Ok(listed) = Command::new("just").arg("--list").current_dir(root()).output() else {
        eprintln!("just is not installed; the justfile text check above stands in");
        return;
    };
    assert!(listed.status.success(), "just --list failed: {}", String::from_utf8_lossy(&listed.stderr));
    assert!(
        String::from_utf8_lossy(&listed.stdout).contains("catalog-live"),
        "just --list lacks catalog-live"
    );
    let dry = Command::new("just").args(["--dry-run", "ci"]).current_dir(root()).output().expect("just runs");
    let shown = String::from_utf8_lossy(&dry.stderr).into_owned() + &String::from_utf8_lossy(&dry.stdout);
    assert!(dry.status.success(), "just --dry-run ci failed: {shown}");
    assert!(
        !shown.contains("catalog-live") && !shown.contains("agents --data-dir"),
        "ci runs catalog-live: {shown}"
    );
}
