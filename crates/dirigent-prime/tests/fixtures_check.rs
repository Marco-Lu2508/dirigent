//! Checks the committed fixtures: every line is JSON, every file starts with a `daemon_hello` at protocol 7, and
//! none leaks the machine's paths, user name or credentials. Also checks that the harness leaves no process behind.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use support::real_prime::{processes_mentioning, wait_no_processes};

const FIXTURE_COUNT: usize = 7;

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn fixture_files() -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(fixture_dir())
        .expect("fixture dir exists")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .collect();
    files.sort();
    files
}

#[test]
fn fixtures_are_complete_json_lines_starting_with_hello() {
    let files = fixture_files();
    assert_eq!(files.len(), FIXTURE_COUNT, "expected {FIXTURE_COUNT} fixture files, found {}", files.len());
    for path in files {
        let text = fs::read_to_string(&path).expect("read fixture");
        let mut lines = text.lines();
        let first: Value =
            serde_json::from_str(lines.next().expect("non-empty fixture")).expect("first line is JSON");
        let frame = &first["frame"];
        assert_eq!(frame["type"], "daemon_hello", "{}: first frame", path.display());
        assert_eq!(frame["protocol"]["version"], 7, "{}: protocol version", path.display());
        for (n, line) in lines.enumerate() {
            let value: Value = serde_json::from_str(line)
                .unwrap_or_else(|e| panic!("{}: line {} is not JSON: {e}", path.display(), n + 2));
            assert!(value["dir"] == "in" || value["dir"] == "out", "{}: bad dir", path.display());
        }
    }
}

#[test]
fn fixtures_contain_no_paths_user_names_or_credentials() {
    let home = std::env::var("HOME").unwrap_or_default();
    let user = std::env::var("USER").unwrap_or_default();
    let banned = ["/opt/data", "/tmp/prime-h-", "/home/hermes", "sk-", "api_key", "apiKey", "Bearer "];
    for path in fixture_files() {
        let text = fs::read_to_string(&path).expect("read fixture");
        for needle in banned {
            assert!(!text.contains(needle), "{} contains {needle:?}", path.display());
        }
        if home.len() > 1 {
            assert!(!text.contains(&home), "{} contains the home path", path.display());
        }
        if user.len() >= 3 {
            assert!(!text.contains(&user), "{} contains the user name", path.display());
        }
    }
}

#[test]
fn harness_leaves_no_process_behind() {
    // A unique needle that no live process can contain unless the harness started it.
    let needle = format!("/prime-h-no-such-run-{}", std::process::id());
    assert_eq!(processes_mentioning(&needle), Vec::<u32>::new());
    assert_eq!(wait_no_processes(&needle), Vec::<u32>::new());
}
