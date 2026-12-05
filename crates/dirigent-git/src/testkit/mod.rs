//! Fixture repositories for tests, enabled by the `testkit` feature.

// Test-only code (AGENTS.md allows expect in tests): a failed fixture step should panic with its message.
#![allow(clippy::expect_used, clippy::unwrap_used)]
//!
//! [`run_for_tests`] exposes the hardened runner with explicit per-call limits, so integration tests
//! can drive fake `git` programs. It is not a production entry point.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::error::GitError;
use crate::runner::{GitRunner, RunSpec};

pub mod fixture;
pub mod rng;

pub use fixture::FixtureRepo;
pub use rng::Rng;

/// Outcome of [`run_for_tests`]. A non-zero `code` is not an error.
#[derive(Debug)]
pub struct TestOutput {
    /// Exit code, `None` when killed by a signal.
    pub code: Option<i32>,
    /// Standard output, cut at the requested cap.
    pub stdout: Vec<u8>,
    /// True when standard output was longer than the cap.
    pub truncated: bool,
    /// Standard error, with URL credentials removed.
    pub stderr: String,
}

/// Runs `git <args>` through the runner with explicit limits. Test-only: production code goes through `Repo`.
///
/// # Errors
/// The errors of [`GitRunner`] `run`: timeout, missing program, invalid input.
pub async fn run_for_tests(
    runner: &GitRunner,
    cwd: &Path,
    args: &[&str],
    timeout: Duration,
    max_stdout: usize,
) -> Result<TestOutput, GitError> {
    let owned_args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let run_spec = RunSpec { timeout, stdin: None, max_stdout, read_only: true, env: Vec::new() };
    let result = runner.run(cwd, &owned_args, run_spec).await?;
    Ok(TestOutput {
        code: result.code,
        stdout: result.stdout,
        truncated: result.truncated,
        stderr: result.stderr,
    })
}
