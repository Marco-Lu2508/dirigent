//! Runs the shared integration suite (`suite.rs`) against each of the four forge adapters, each with its own fixtures.
//! Test 3 of PI8: every adapter must run exactly the scenario list `suite::SCENARIOS`, so a scenario missing for one
//! forge fails here.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod suite;
mod support;

use dirigent_forge::client::ForgeClient;
use dirigent_forge::forgejo::ForgejoForge;
use dirigent_forge::gitea::GiteaForge;
use dirigent_forge::github::GithubForge;
use dirigent_forge::gitlab::GitlabForge;
use dirigent_types::ForgeKind;
use suite::{SCENARIOS, SuiteForge, fixture, ok};
use support::stub::Canned;

/// Runs one forge's suite and asserts it executed exactly the shared scenario list.
async fn check<F: SuiteForge>(dir: &str) {
    let ran = suite::run::<F>(dir).await;
    assert_eq!(ran, SCENARIOS.to_vec(), "{dir} did not run the shared scenario list");
}

impl SuiteForge for GithubForge {
    const KIND: ForgeKind = ForgeKind::GitHub;

    fn wrap(client: ForgeClient) -> Self {
        GithubForge::new(client)
    }

    fn checks_script(dir: &str) -> Vec<Canned> {
        vec![ok(&fixture(dir, "pull")), ok(&fixture(dir, "checks"))]
    }
}

impl SuiteForge for GitlabForge {
    const KIND: ForgeKind = ForgeKind::GitLab;

    fn wrap(client: ForgeClient) -> Self {
        GitlabForge::new(client)
    }

    fn checks_script(dir: &str) -> Vec<Canned> {
        vec![ok(&fixture(dir, "pull")), ok(&fixture(dir, "pipelines")), ok(&fixture(dir, "jobs"))]
    }
}

impl SuiteForge for GiteaForge {
    const KIND: ForgeKind = ForgeKind::Gitea;

    fn wrap(client: ForgeClient) -> Self {
        GiteaForge::new(client)
    }

    fn checks_script(dir: &str) -> Vec<Canned> {
        vec![ok(&fixture(dir, "pull")), ok(&fixture(dir, "checks")), ok("[]")]
    }
}

impl SuiteForge for ForgejoForge {
    const KIND: ForgeKind = ForgeKind::Forgejo;

    fn wrap(client: ForgeClient) -> Self {
        ForgejoForge::new(client)
    }

    fn checks_script(dir: &str) -> Vec<Canned> {
        vec![ok(&fixture(dir, "pull")), ok(&fixture(dir, "checks")), ok("[]")]
    }
}

#[tokio::test]
async fn github_suite() {
    check::<GithubForge>("github").await;
}

#[tokio::test]
async fn gitlab_suite() {
    check::<GitlabForge>("gitlab").await;
}

#[tokio::test]
async fn gitea_suite() {
    check::<GiteaForge>("gitea").await;
}

#[tokio::test]
async fn forgejo_suite() {
    check::<ForgejoForge>("forgejo").await;
}
