//! Shared helpers of the capability tests: fake binaries written as shell scripts, fixtures, process checks.
#![allow(dead_code, clippy::expect_used)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The parent environment of the tests: a PATH, a fake token and a fake secret that must never reach a child.
pub fn parent_env(extra: &[(&str, &str)]) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    let mut env = vec![("PATH".into(), "/usr/bin:/bin".into()), ("HOME".into(), "/tmp".into())];
    env.push(("DIRIGENT_TOKEN".into(), "x".into()));
    env.push(("DIRIGENT_DATA_DIR".into(), "/data".into()));
    env.push(("OPENAI_API_KEY".into(), "not-a-real-key".into()));
    for (name, value) in extra {
        env.push(((*name).into(), (*value).into()));
    }
    env
}

/// Writes an executable `#!/bin/sh` script `name` into `dir` and returns its path.
pub fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    path
}

/// The text of a fixture under `tests/fixtures/capabilities`.
pub fn fixture(relative: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/capabilities").join(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The path of a fixture file.
pub fn fixture_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/capabilities").join(relative)
}

/// Whether `/proc/<pid>` exists at all (a zombie still has an entry, so this is false only after the reaping).
pub fn entry_exists(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// Whether the process runs (a zombie waiting for its parent or for init is not running).
pub fn is_running(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|stat| {
            stat.rsplit(')').next().and_then(|rest| rest.split_whitespace().next().map(str::to_owned))
        })
        .is_some_and(|state| state != "Z")
}

/// Polls `check` until it is true or two seconds passed.
pub fn eventually(check: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if check() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    check()
}

/// Number of lines of the counter file (0 when it does not exist).
pub fn count_lines(path: &Path) -> usize {
    std::fs::read_to_string(path).map_or(0, |text| text.lines().count())
}
