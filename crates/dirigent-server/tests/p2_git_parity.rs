//! GIT34 parity: every operation of the spec's matrix, performed through the route on one fixture and through the git
//! CLI on an identical fixture, compared by git's own output and the content of every file.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

#[allow(dead_code)] // this binary uses the server and fixture helpers of git_support
mod git_support;
mod support;

#[path = "p2_git_parity/rows.rs"]
mod rows;
#[path = "p2_git_parity/runner.rs"]
mod runner;
#[path = "p2_git_parity/setups.rs"]
mod setups;
#[path = "p2_git_parity/snapshot.rs"]
mod snapshot;

/// Every row performs one operation both ways and asserts equal results. The first failing row stops the test and
/// its message names the row.
#[tokio::test]
async fn every_operation_matches_the_git_cli() {
    let table = rows::rows();
    assert!(table.len() >= 20, "the matrix has at least 20 rows, found {}", table.len());
    for row in &table {
        runner::run_row(row).await;
    }
}
