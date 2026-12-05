//! The runner of one parity row: the route steps on one fixture, the CLI twin on another, then the snapshots.

use std::path::Path;

use dirigent_git::testkit::FixtureRepo;
use serde_json::json;

use crate::git_support::GitTestServer;
use crate::rows::Row;
use crate::snapshot::snapshot;
use crate::support::TestOptions;

/// Canonical text of a folder, as git prints it.
fn canonical(path: &Path) -> String {
    std::fs::canonicalize(path).expect("canonical folder").display().to_string()
}

/// Runs a CLI command that may fail (a conflicting merge exits 1) with the fixed test identity; the status is ignored.
fn cli_allow_fail(root: &Path, args: &[&str]) {
    let _ = std::process::Command::new("git")
        .current_dir(root)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", root)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "T")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "T")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .env("LC_ALL", "C")
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output();
}

/// Settings of the API side: the fixture and the folder of the linked worktree are project roots, so a worktree
/// created inside the temporary folder is allowed.
fn options(roots: &[String]) -> TestOptions {
    let settings = json!({
        "general": { "project_roots": roots },
        "git": { "author": { "name": "Tester", "email": "tester@example.com" } },
    });
    TestOptions { settings: Some(settings), ..TestOptions::default() }
}

/// Performs one row both ways and asserts that the two repositories are equal. Every message names the row.
pub async fn run_row(row: &Row) {
    let api_dir = tempfile::TempDir::new().expect("tempdir");
    let cli_dir = tempfile::TempDir::new().expect("tempdir");
    let api_wt = api_dir.path().join("wt").display().to_string();
    let cli_wt = cli_dir.path().join("wt").display().to_string();

    let api_fx = FixtureRepo::new();
    (row.setup)(&api_fx, &api_wt);
    let cli_fx = FixtureRepo::new();
    (row.setup)(&cli_fx, &cli_wt);

    let roots = vec![canonical(api_fx.root()), canonical(api_dir.path())];
    let server = GitTestServer::start_with_options(options(&roots), api_fx).await;
    let repo = json!({ "type": "project", "project_id": server.project.as_str(), "worktree": null });

    for step in &row.steps {
        let body = (step.body)(&repo, &api_wt);
        let (status, reply) = server.post(step.route, &body).await;
        assert_eq!(status, 200, "row {}: {} with {body} answered {reply}", row.name, step.route);
    }

    for argv in &row.cli {
        let args: Vec<String> = argv.iter().map(|a| a.replace("{WT}", &cli_wt)).collect();
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        match refs.first() {
            Some(&"!") => cli_allow_fail(cli_fx.root(), &refs[1..]),
            _ => {
                let _ = cli_fx.git(&refs);
            }
        }
    }

    let api = snapshot(&server.fixture);
    let cli = snapshot(&cli_fx);
    assert_eq!(api, cli, "row {}: the API result differs from the git CLI result", row.name);
}
