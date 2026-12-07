//! Dependency hygiene of `dirigent-diff` (task `GIT0b`, test 2): the crate also builds for `wasm32-unknown-unknown`, so
//! no async runtime may appear anywhere in its normal dependency tree.

#![allow(clippy::expect_used, reason = "tests report tool failures with expect messages")]

use std::process::Command;

#[test]
fn normal_dependency_tree_has_no_tokio() {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let output = Command::new(cargo)
        .args(["tree", "-p", "dirigent-diff", "-e", "normal", "--prefix", "none", "--offline", "--locked"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run cargo tree");
    let tree = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(output.status.success(), "cargo tree failed: {}", String::from_utf8_lossy(&output.stderr));
    assert!(
        tree.lines().any(|line| line.starts_with("dirigent-diff ")),
        "tree lists the crate itself: {tree}"
    );
    let offenders: Vec<&str> = tree.lines().filter(|line| line.starts_with("tokio ")).collect();
    assert!(offenders.is_empty(), "tokio in the dirigent-diff dependency tree: {offenders:?}");
}
