//! The server side of the git benchmarks: `diff_10k_server_ms`, `git_status_5k_ms` and `git_idle_rss_mb`.
//!
//! The in-process app (`harness::start`) serves the requests over loopback HTTP, so the timings include the git
//! process, parsing, hashing and JSON. Fixtures are generated from fixed contents in temporary repositories that are
//! deleted afterwards. Timings are only meaningful on an idle machine; a run on a loaded machine must say so.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

use anyhow::{Context, bail, ensure};
use dirigent_git::testkit::FixtureRepo;
use dirigent_protocol::routes;
use serde_json::{Value, json};

use crate::cold_start::read_rss_mb;
use crate::harness::{self, Client};
use crate::stats;

/// Warm-up requests before the timed ones of a full run.
const WARMUPS: usize = 2;
/// Tracked files of each repository in the idle-RSS set: small, so the set measures the server, not the fixtures.
const WATCH_FILES: usize = 10;
const WATCH_CHANGES: usize = 2;
/// Repositories whose watchers are opened for the idle-RSS metric.
const WATCHED: usize = 8;

/// Sizes of one run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sizes {
    /// Lines of the single changed file; every line changes.
    pub big_lines: usize,
    /// Tracked files of the status fixture.
    pub files: usize,
    /// Changed files of the status fixture.
    pub changes: usize,
    /// Timed requests per metric.
    pub runs: usize,
    /// Status calls spread over the watched repositories.
    pub status_calls: usize,
}

/// The sizes of a full run.
pub const FULL: Sizes = Sizes { big_lines: 10_000, files: 5_000, changes: 200, runs: 7, status_calls: 100 };
/// The sizes of the smoke test.
pub const SMOKE: Sizes = Sizes { big_lines: 500, files: 50, changes: 10, runs: 1, status_calls: 8 };

/// Fails with a message naming `git` when the binary is missing; the server cannot run without it.
fn require_git() -> anyhow::Result<()> {
    let found = Command::new("git").arg("--version").output().is_ok_and(|out| out.status.success());
    ensure!(found, "git is required on PATH for the git server benchmark, and it was not found");
    Ok(())
}

/// A repository whose single file has `lines` lines, all of them changed in the work tree.
fn big_diff_fixture(lines: usize) -> FixtureRepo {
    let repo = FixtureRepo::new();
    let mut base = String::new();
    let mut changed = String::new();
    for i in 0..lines {
        let _ = writeln!(base, "let value_{i} = {i};");
        let _ = writeln!(changed, "let value_{i} = {};", i + 1);
    }
    repo.write_bytes("src/large.rs", base.as_bytes());
    let _ = repo.git(&["add", "-A"]);
    let _ = repo.git(&["commit", "-q", "-m", "base"]);
    repo.write_bytes("src/large.rs", changed.as_bytes());
    repo
}

/// A repository with `files` tracked files in committed state, the first `changes` of them rewritten.
fn wide_fixture(files: usize, changes: usize) -> FixtureRepo {
    let repo = FixtureRepo::new();
    for f in 0..files {
        repo.write_bytes(&format!("pkg/m{f:04}/file.txt"), format!("file {f}\n").as_bytes());
    }
    let _ = repo.git(&["add", "-A"]);
    let _ = repo.git(&["commit", "-q", "-m", "base"]);
    for f in 0..changes {
        repo.write_bytes(&format!("pkg/m{f:04}/file.txt"), format!("file {f} changed\n").as_bytes());
    }
    repo
}

/// Allows `root` in the server's project roots (the server refuses folders outside them), then registers it as a
/// project and returns the repository reference the git routes take. `allowed` holds every root so far: a settings
/// merge patch replaces arrays, so the whole list is sent each time.
async fn add_project(client: &Client, allowed: &mut Vec<String>, root: &Path) -> anyhow::Result<Value> {
    allowed.push(root.display().to_string());
    let (status, body) = client
        .call(routes::SETTINGS_UPDATE, &json!({ "patch": { "general": { "project_roots": allowed } } }))
        .await?;
    if status != 200 {
        bail!("allowing the project root answered {status}: {body}");
    }
    let (status, body) =
        client.call(routes::PROJECT_ADD, &json!({ "path": root.display().to_string() })).await?;
    if status != 200 {
        bail!("adding the project answered {status}: {body}");
    }
    Ok(json!({ "type": "project", "project_id": body["id"], "worktree": null }))
}

/// Posts `body` to `path` `warmup + runs` times and returns the median of the timed requests, in milliseconds.
/// A non-200 answer fails the run: a timing of an error is not a measurement.
async fn timed(client: &Client, path: &str, body: &Value, warmup: usize, runs: usize) -> anyhow::Result<f64> {
    let mut samples = Vec::with_capacity(runs);
    for i in 0..warmup + runs {
        let began = Instant::now();
        let (status, reply) = client.call(path, body).await?;
        let ms = began.elapsed().as_secs_f64() * 1_000.0;
        if status != 200 {
            bail!("{path} answered {status}: {reply}");
        }
        if i >= warmup {
            samples.push(ms);
        }
    }
    stats::median(&mut samples).context("no timed runs")
}

/// `git/diff/file` of `path` in the work tree of the repository `repo`.
fn diff_body(repo: &Value, path: &str) -> Value {
    json!({ "repo": repo, "scope": { "type": "work_tree" }, "path": path })
}

/// Runs the server measurements against an in-process server and returns the three metrics.
///
/// # Errors
///
/// Fails when `git` is missing, the server cannot start, a request answers with an error, or RSS cannot be read.
pub async fn run(smoke: bool) -> anyhow::Result<BTreeMap<String, f64>> {
    require_git()?;
    let sizes = if smoke { SMOKE } else { FULL };
    let warmup = if smoke { 0 } else { WARMUPS };
    let data = tempfile::tempdir().context("cannot create the git benchmark data directory")?;
    let running = harness::start(data.path(), Vec::new()).await?;
    let client = Client::pair(running.addr).await?;
    let mut metrics = BTreeMap::new();

    let big = big_diff_fixture(sizes.big_lines);
    let mut allowed = Vec::new();
    let big_repo = add_project(&client, &mut allowed, big.root()).await?;
    let diff = diff_body(&big_repo, "src/large.rs");
    let diff_ms = timed(&client, routes::GIT_DIFF_FILE, &diff, warmup, sizes.runs).await?;
    metrics.insert("diff_10k_server_ms".to_owned(), diff_ms);

    let wide = wide_fixture(sizes.files, sizes.changes);
    let wide_repo = add_project(&client, &mut allowed, wide.root()).await?;
    let status_ms =
        timed(&client, routes::GIT_STATUS, &json!({ "repo": wide_repo }), warmup, sizes.runs).await?;
    metrics.insert("git_status_5k_ms".to_owned(), status_ms);

    // Idle RSS: open a watcher per repository with one status call each, then spread the rest of the calls.
    // The server runs in this process, so the RSS read is the process that serves the requests.
    let watched: Vec<FixtureRepo> = (0..WATCHED).map(|_| wide_fixture(WATCH_FILES, WATCH_CHANGES)).collect();
    let mut refs = Vec::with_capacity(WATCHED);
    for repo in &watched {
        refs.push(add_project(&client, &mut allowed, repo.root()).await?);
    }
    for i in 0..sizes.status_calls.max(refs.len()) {
        let repo = &refs[i % refs.len()];
        let (status, reply) = client.call(routes::GIT_STATUS, &json!({ "repo": repo })).await?;
        if status != 200 {
            bail!("status answered {status}: {reply}");
        }
    }
    metrics.insert("git_idle_rss_mb".to_owned(), read_rss_mb(std::process::id())?);
    drop(running);
    Ok(metrics)
}
