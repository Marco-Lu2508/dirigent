//! Build script: makes sure the folder embedded by `assets.rs` exists. When `just ui-build` has not run, it writes a
//! placeholder `index.html`, so `cargo build` works without trunk. The folder is git-ignored and never committed.

use std::path::PathBuf;

/// Shown in place of the UI when the browser build is missing.
const PLACEHOLDER: &str = "<!doctype html>\n<html lang=\"en\">\n<head><meta charset=\"utf-8\"><title>Dirigent</title></head>\n<body>\n<h1>UI not built</h1>\n<p>UI not built: run <code>just ui-build</code> and rebuild the server.</p>\n</body>\n</html>\n";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../dirigent-ui/dist");
    let Some(manifest) = std::env::var_os("CARGO_MANIFEST_DIR") else {
        println!("cargo:warning=CARGO_MANIFEST_DIR is not set; skipping the UI placeholder");
        return;
    };
    let dist: PathBuf = PathBuf::from(manifest).join("..").join("dirigent-ui").join("dist");
    let index = dist.join("index.html");
    if index.is_file() {
        return;
    }
    if let Err(err) = std::fs::create_dir_all(&dist) {
        println!("cargo:warning=cannot create {}: {err}", dist.display());
        return;
    }
    if let Err(err) = std::fs::write(&index, PLACEHOLDER) {
        println!("cargo:warning=cannot write {}: {err}", index.display());
    }
}
