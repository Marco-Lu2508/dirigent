//! Helpers shared by the integration tests.
#![allow(dead_code, missing_docs, clippy::unwrap_used, clippy::expect_used)]

pub mod antigravity_db;
pub mod cursor_db;
pub mod opencode_db;
pub mod opencode_v2_db;

use std::path::{Path, PathBuf};

pub mod hermes_db;
pub mod primecortex_db;

use dirigent_history::timestamp::parse_rfc3339_ms;

/// The synthetic Claude Code `projects` directory checked into the repository.
pub fn claude_fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/claude/projects")
}

/// Session ids of the fixture files.
pub const BASIC: &str = "0b9a1c2e-1111-4a5b-8c9d-000000000001";
pub const EDGE: &str = "0b9a1c2e-2222-4a5b-8c9d-000000000002";
pub const MINIMAL: &str = "0b9a1c2e-3333-4a5b-8c9d-000000000003";
pub const EMPTY: &str = "0b9a1c2e-4444-4a5b-8c9d-000000000004";

/// Path of a fixture session file below `projects`.
pub fn session_file(projects: &Path, id: &str) -> PathBuf {
    let project = if id == MINIMAL { "-home-dev-other-proj" } else { "-home-dev-demo" };
    projects.join(project).join(format!("{id}.jsonl"))
}

/// Copies a directory tree (files and directories only).
pub fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A fresh copy of the Claude fixtures in a temporary directory; returns the guard and the `projects` path.
pub fn claude_fixtures_copy() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let projects = dir.path().join("projects");
    copy_dir(&claude_fixtures(), &projects);
    (dir, projects)
}

/// Milliseconds of an RFC 3339 timestamp, for expectations.
pub fn ms(text: &str) -> i64 {
    parse_rfc3339_ms(text).unwrap()
}
