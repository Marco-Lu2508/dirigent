#![allow(clippy::expect_used, clippy::unwrap_used)]

//! Forgejo adapter acceptance tests (PI7): the pull-request state mapping equals the Gitea mapping on the same synthetic
//! data, issue listing and merge work against the Forgejo fixtures, and the adapter uses the Gitea endpoints. All
//! requests go to the local stub. Test 1 of the plan (the shared suite, PI8) is not in this task.

mod support;

use dirigent_forge::Forge;
use dirigent_forge::ForgeToken;
use dirigent_forge::base_url::Resolved;
use dirigent_forge::client::ForgeClient;
use dirigent_forge::forgejo::ForgejoForge;
use dirigent_forge::forgejo::map;
use dirigent_forge::gitea::GiteaForge;
use dirigent_forge::model::{ForgeId, ForgeItemKind, ForgeRef, MergeMethod};
use dirigent_types::{ForgeConfig, ForgeKind};
use support::stub::{Canned, Stub};
use url::Url;

const ISSUES: &str = include_str!("fixtures/forgejo/issues.json");
const PULLS: &str = include_str!("fixtures/forgejo/pulls.json");
const MERGE_OK: &str = include_str!("fixtures/forgejo/merge_ok.json");
const GITEA_PULLS: &str = include_str!("fixtures/gitea/pulls.json");

/// Page limit large enough that no fixture list is truncated.
const MAX_PAGES: u32 = 10;

fn client_for(stub: &Stub, kind: ForgeKind) -> ForgeClient {
    let port = stub.addr().port();
    let base = format!("http://127.0.0.1:{port}/");
    let config = ForgeConfig {
        id: ForgeId::parse("stub").expect("valid forge id"),
        kind,
        base_url: base.clone(),
        allow_private_hosts: Vec::new(),
        allow_insecure_loopback: true,
        max_pages: MAX_PAGES,
        has_token: true,
    };
    let resolved = Resolved { url: Url::parse(&base).expect("valid base url"), addr: stub.addr() };
    ForgeClient::new(config, Some(ForgeToken::from("test-token-0000")), resolved).expect("client builds")
}

fn forgejo_for(stub: &Stub) -> ForgejoForge {
    ForgejoForge::new(client_for(stub, ForgeKind::Forgejo))
}

fn item_ref(kind: ForgeItemKind, number: u64) -> ForgeRef {
    ForgeRef {
        forge: ForgeId::parse("stub").expect("valid forge id"),
        owner: "example-org".to_owned(),
        repo: "example-repo".to_owned(),
        kind,
        number,
    }
}

fn request_line(stub: &Stub, index: usize) -> String {
    stub.requests()[index].lines().next().unwrap_or_default().to_owned()
}

// Test 2: `list_pulls` on the Forgejo pulls fixture gives the same ItemState values as the Gitea adapter on the
// same synthetic data (the Gitea fixture has the same two pulls).
#[tokio::test]
async fn list_pulls_states_match_gitea() {
    let stub = Stub::start(vec![Canned::new(200, &[], PULLS), Canned::new(200, &[], "[]")]).await;
    let forgejo = forgejo_for(&stub).list_pulls("example-org", "example-repo").await.unwrap();

    let stub = Stub::start(vec![Canned::new(200, &[], GITEA_PULLS), Canned::new(200, &[], "[]")]).await;
    let gitea = GiteaForge::new(client_for(&stub, ForgeKind::Gitea))
        .list_pulls("example-org", "example-repo")
        .await
        .unwrap();

    let forgejo_states: Vec<_> = forgejo.items.iter().map(|p| (p.number, p.state, p.draft)).collect();
    let gitea_states: Vec<_> = gitea.items.iter().map(|p| (p.number, p.state, p.draft)).collect();
    assert_eq!(forgejo_states, gitea_states);
    assert_eq!(forgejo.items[0].state, dirigent_forge::model::ItemState::Merged);
    assert_eq!(forgejo.items[1].state, dirigent_forge::model::ItemState::Open);
}

// Forgejo issue listing on the Forgejo fixture: the pull-request entries are absent and the rest are mapped.
#[tokio::test]
async fn list_issues_maps_forgejo_fixture() {
    let stub = Stub::start(vec![Canned::new(200, &[], ISSUES), Canned::new(200, &[], "[]")]).await;
    let page = forgejo_for(&stub).list_issues("example-org", "example-repo").await.unwrap();
    assert_eq!(page.items.len(), 2);
    assert_eq!(page.items[0].number, 7);
    assert_eq!(page.items[1].number, 8);
    assert!(!page.truncated);
    assert!(request_line(&stub, 0).starts_with("GET /api/v1/repos/example-org/example-repo/issues?"));
}

// Merge uses the Gitea endpoint with the `Do` field, and the Forgejo merge answer maps to merged: true.
#[tokio::test]
async fn merge_pull_uses_gitea_endpoint() {
    let stub = Stub::start(vec![Canned::new(200, &[], MERGE_OK)]).await;
    let item = item_ref(ForgeItemKind::Pull, 21);
    let outcome = forgejo_for(&stub).merge_pull(&item, MergeMethod::Squash).await.unwrap();
    assert!(outcome.merged);
    assert_eq!(outcome.message, "Pull Request has been merged");
    assert!(
        request_line(&stub, 0).starts_with("POST /api/v1/repos/example-org/example-repo/pulls/21/merge ")
    );
}

// Checks come from the commit statuses of the pull request's head commit, on the Gitea endpoint: first the pull
// request (for its head sha), then `/commits/<sha>/statuses`. The request paths are asserted, because a stub answers
// whatever path it is asked for.
#[tokio::test]
async fn list_checks_reads_the_commit_statuses_of_the_head() {
    let pull = include_str!("fixtures/forgejo/suite/pull.json");
    let checks = include_str!("fixtures/forgejo/suite/checks.json");
    let stub = Stub::start(vec![
        Canned::new(200, &[], pull),
        Canned::new(200, &[], checks),
        Canned::new(200, &[], "[]"),
    ])
    .await;
    let runs = forgejo_for(&stub).list_checks(&item_ref(ForgeItemKind::Pull, 21)).await.unwrap();
    assert!(!runs.is_empty(), "the fixture holds check entries");
    assert!(
        request_line(&stub, 0).starts_with("GET /api/v1/repos/example-org/example-repo/pulls/21 "),
        "{}",
        request_line(&stub, 0)
    );
    assert!(
        request_line(&stub, 1).starts_with(
            "GET /api/v1/repos/example-org/example-repo/commits/a1b2c3d4e5f60718293a4b5c6d7e8f9012345678/statuses"
        ),
        "{}",
        request_line(&stub, 1)
    );
}

// The module re-exports the Gitea mapper: the same function gives the same result on the same bytes.
#[test]
fn map_reexports_gitea_mapper() {
    let forgejo = map::pulls(PULLS.as_bytes()).unwrap();
    let gitea = dirigent_forge::gitea::map::pulls(PULLS.as_bytes()).unwrap();
    assert_eq!(forgejo, gitea);
}
