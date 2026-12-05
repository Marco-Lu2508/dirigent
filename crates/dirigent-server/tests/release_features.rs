//! Release builds must carry the `sandbox` cargo feature (ADR 0002). Without it the server answers "no sandbox
//! support" to every sandbox call, which a manual run of gate G2 found once. These tests read the two files that
//! build the shipped binaries and fail when either stops selecting the feature.
#![allow(clippy::expect_used, missing_docs)]

use std::path::PathBuf;

fn repo_file(relative: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::read_to_string(root.join(relative)).unwrap_or_else(|e| panic!("read {relative}: {e}"))
}

/// Every `cargo build` command of `text` that builds the server, with its continuation lines joined: a command
/// starts at a line holding `cargo build` and ends at the first line that neither ends in a backslash nor is
/// followed by an argument line (a YAML folded block continues on lines of the same indentation that start with `-`).
fn server_builds(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut builds = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].contains("cargo build") {
            let base = lines[i].len() - lines[i].trim_start().len();
            let mut command = lines[i].trim().trim_end_matches('\\').trim().to_owned();
            let mut j = i + 1;
            while j < lines.len() {
                let indent = lines[j].len() - lines[j].trim_start().len();
                let continues_backslash = lines[j - 1].trim_end().ends_with('\\');
                let deeper_argument = indent >= base && lines[j].trim().starts_with('-');
                if !(continues_backslash || deeper_argument) {
                    break;
                }
                command.push(' ');
                command.push_str(lines[j].trim().trim_end_matches('\\').trim());
                j += 1;
            }
            if command.contains("dirigent-server") {
                builds.push(command);
            }
            i = j;
        } else {
            i += 1;
        }
    }
    builds
}

#[test]
fn the_dockerfile_builds_the_server_with_the_sandbox_feature() {
    let builds = server_builds(&repo_file("Dockerfile"));
    assert!(!builds.is_empty(), "no `cargo build` of dirigent-server found in the Dockerfile");
    for build in &builds {
        assert!(
            build.contains("dirigent-server/sandbox"),
            "the Dockerfile builds without the sandbox feature: {build}"
        );
    }
}

#[test]
fn the_release_workflow_builds_the_server_with_the_sandbox_feature() {
    let builds = server_builds(&repo_file(".github/workflows/release.yml"));
    assert!(!builds.is_empty(), "no `cargo build` of dirigent-server found in release.yml");
    for build in &builds {
        assert!(
            build.contains("dirigent-server/sandbox"),
            "release.yml builds without the sandbox feature: {build}"
        );
    }
}

#[test]
fn the_parser_sees_a_build_without_the_feature() {
    let broken = "      - name: Build\n        run: >\n          cargo build --release --locked\n          -p dirigent-server --bin dirigent\n      - name: Package\n";
    let found = server_builds(broken);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(!found[0].contains("dirigent-server/sandbox"));
}
