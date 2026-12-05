//! Shared helpers for the integration tests: fake `git` programs and runner construction.

#![allow(clippy::unwrap_used, clippy::expect_used)]
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use dirigent_git::{GitConfig, GitRunner};
use tempfile::TempDir;

/// A temporary directory holding a fake `git` script and a per-test git home.
pub struct Shim {
    /// Keeps the directory alive for the test.
    pub dir: TempDir,
    /// Path of the executable script.
    pub program: PathBuf,
}

/// Writes `#!/bin/sh`, a probe guard and `body` into `<tmp>/git` and makes it executable. The guard makes the script
/// exit at once when called with `--shim-probe`, which `wait_until_executable` uses without running `body`.
pub fn shim(body: &str) -> Shim {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().expect("tempdir");
    let program = dir.path().join("git");
    std::fs::write(&program, format!("#!/bin/sh\n[ \"$1\" = --shim-probe ] && exit 0\n{body}\n"))
        .expect("write shim");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    wait_until_executable(&program);
    Shim { dir, program }
}

/// Runs the freshly written script once and retries while the kernel answers ETXTBSY ("Text file busy").
///
/// Another test thread that forks while this thread still holds the script open for writing keeps a copy of the
/// write descriptor until its own exec, and every exec of the script fails with ETXTBSY meanwhile. The race is
/// short, so a bounded retry makes the shim reliable without touching the runner under test.
fn wait_until_executable(program: &Path) {
    const ETXTBSY: i32 = 26;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match std::process::Command::new(program).arg("--shim-probe").output() {
            Err(e) if e.raw_os_error() == Some(ETXTBSY) && std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            _ => return,
        }
    }
}

/// Runner config that uses `program`, with a git home inside `dir`.
pub fn config_for(program: &Path, dir: &Path) -> GitConfig {
    GitConfig { program: program.to_path_buf(), home: dir.join("git-home"), ..GitConfig::default() }
}

/// Builds a runner for `program` with the default limits and the given concurrency.
pub fn runner_with(program: &Path, dir: &Path, max_concurrent: usize) -> Arc<GitRunner> {
    let cfg = GitConfig { max_concurrent, ..config_for(program, dir) };
    GitRunner::new(cfg)
}

/// Path of a scratch file inside `dir`, as a string for shell scripts.
pub fn scratch(dir: &Path, name: &str) -> String {
    dir.join(name).to_string_lossy().into_owned()
}
