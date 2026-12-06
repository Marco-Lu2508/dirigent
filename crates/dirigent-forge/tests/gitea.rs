#![allow(clippy::expect_used, clippy::unwrap_used)]

//! Gitea adapter acceptance tests (PI6): sub-path base URL, pull and issue mapping, commit-status states, merge
//! outcomes, and `page` / `per_page` paging that stops at the first empty page. All requests go to the local stub.

mod support;

use dirigent_forge::Forge;
use dirigent_forge::ForgeToken;
use dirigent_forge::base_url::Resolved;
use dirigent_forge::client::ForgeClient;
use dirigent_forge::error::ForgeError;
use dirigent_forge::gitea::GiteaForge;
use dirigent_forge::model::{CheckState, ForgeId, ForgeItemKind, ForgeRef, ItemState, MergeMethod};
use dirigent_types::{ForgeConfig, ForgeKind};
use support::stub::{Canned, Stub};
use url::Url;

const ISSUES: &str = include_str!("fixtures/gitea/issues.json");
const PULLS: &str = include_str!("fixtures/gitea/pulls.json");
const PULL_DETAIL: &str = include_str!("fixtures/gitea/pull_detail.json");
const COMMIT_STATUSES: &str = include_str!("fixtures/gitea/commit_statuses.json");
const MERGE_OK: &str = include_str!("fixtures/gitea/merge_ok.json");
const MERGE_CONFLICT: &str = include_str!("fixtures/gitea/merge_conflict.json");

/// Page limit large enough that no fixture list is truncated.
const MAX_PAGES: u32 = 10;

/// A client whose base URL carries a sub-path, as a Gitea instance served under `/gitea/` does.
fn forge_under_subpath(stub: &Stub) -> GiteaForge {
    let port = stub.addr().port();
    let base = format!("http://127.0.0.1:{port}/gitea/");
    let config = ForgeConfig {
        id: ForgeId::parse("stub").expect("valid forge id"),
        kind: ForgeKind::Gitea,
        base_url: base.clone(),
        allow_private_hosts: Vec::new(),
        allow_insecure_loopback: true,
        max_pages: MAX_PAGES,
        has_token: true,
    };
    let resolved = Resolved { url: Url::parse(&base).expect("valid base url"), addr: stub.addr() };
    let client =
        ForgeClient::new(config, Some(ForgeToken::from("test-token-0000")), resolved).expect("client builds");
    GiteaForge::new(client)
}

fn forge_for(stub: &Stub) -> GiteaForge {
    let port = stub.addr().port();
    let base = format!("http://127.0.0.1:{port}/");
    let config = ForgeConfig {
        id: ForgeId::parse("stub").expect("valid forge id"),
        kind: ForgeKind::Gitea,
        base_url: base.clone(),
        allow_private_hosts: Vec::new(),
        allow_insecure_loopback: true,
        max_pages: MAX_PAGES,
        has_token: true,
    };
    let resolved = Resolved { url: Url::parse(&base).expect("valid base url"), addr: stub.addr() };
    let client =
        ForgeClient::new(config, Some(ForgeToken::from("test-token-0000")), resolved).expect("client builds");
    GiteaForge::new(client)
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

/// Request line of the n-th request seen by the stub, for example `GET /api/v1/repos/... HTTP/1.1`.
fn request_line(stub: &Stub, index: usize) -> String {
    stub.requests()[index].lines().next().unwrap_or_default().to_owned()
}

// Test 1: a base URL with a sub-path gives API paths under `/gitea/api/v1/`.
#[tokio::test]
async fn base_url_subpath_is_kept_before_api_v1() {
    let stub = Stub::start(vec![Canned::new(200, &[], "[]")]).await;
    forge_under_subpath(&stub).list_issues("example-org", "example-repo").await.unwrap();
    let line = request_line(&stub, 0);
    assert!(line.starts_with("GET /gitea/api/v1/repos/example-org/example-repo/issues?"), "got {line}");
}

// Test 2: a merged pull (`merged: true`) is Merged; the open draft stays Open with draft set.
#[tokio::test]
async fn list_pulls_maps_merged_to_merged_state() {
    let stub = Stub::start(vec![Canned::new(200, &[], PULLS), Canned::new(200, &[], "[]")]).await;
    let page = forge_for(&stub).list_pulls("example-org", "example-repo").await.unwrap();
    assert_eq!(page.items.len(), 2);
    assert_eq!(page.items[0].number, 20);
    assert_eq!(page.items[0].state, ItemState::Merged);
    assert_eq!(page.items[1].number, 21);
    assert_eq!(page.items[1].state, ItemState::Open);
    assert!(page.items[1].draft);
}

// Test 3: every status of the D6 Gitea table maps to the expected CheckState.
#[tokio::test]
async fn list_checks_maps_every_status() {
    let stub = Stub::start(vec![
        Canned::new(200, &[], PULL_DETAIL),
        Canned::new(200, &[], COMMIT_STATUSES),
        Canned::new(200, &[], "[]"),
    ])
    .await;
    let item = item_ref(ForgeItemKind::Pull, 21);
    let checks = forge_for(&stub).list_checks(&item).await.unwrap();
    let states: Vec<(&str, CheckState)> = checks.iter().map(|c| (c.name.as_str(), c.state)).collect();
    assert_eq!(
        states,
        vec![
            ("ci-build", CheckState::Success),
            ("ci-test", CheckState::Failure),
            ("ci-deploy", CheckState::Failure),
            ("ci-lint", CheckState::Neutral),
            ("ci-queue", CheckState::Pending),
        ]
    );
    // The statuses are read at the head commit of the pull request.
    assert!(request_line(&stub, 1).contains("/commits/a1b2c3d4e5f60718293a4b5c6d7e8f9012345678/statuses"));
}

// Test 4a: a merged answer gives merged: true, and the request is a POST with the `Do` field.
#[tokio::test]
async fn merge_pull_success() {
    let stub = Stub::start(vec![Canned::new(200, &[], MERGE_OK)]).await;
    let item = item_ref(ForgeItemKind::Pull, 21);
    let outcome = forge_for(&stub).merge_pull(&item, MergeMethod::Squash).await.unwrap();
    assert!(outcome.merged);
    assert_eq!(outcome.message, "Pull Request has been merged");
    assert!(
        request_line(&stub, 0).starts_with("POST /api/v1/repos/example-org/example-repo/pulls/21/merge ")
    );
}

// Test 4b: HTTP 409 on merge is Conflict, and the 405 that the merge endpoint can also answer is Conflict too.
#[tokio::test]
async fn merge_pull_conflict_is_conflict() {
    let stub = Stub::start(vec![Canned::new(409, &[], MERGE_CONFLICT)]).await;
    let item = item_ref(ForgeItemKind::Pull, 21);
    let error = forge_for(&stub).merge_pull(&item, MergeMethod::Merge).await.unwrap_err();
    assert_eq!(error, ForgeError::Conflict);

    let stub = Stub::start(vec![Canned::new(405, &[], MERGE_CONFLICT)]).await;
    let error = forge_for(&stub).merge_pull(&item, MergeMethod::Merge).await.unwrap_err();
    assert_eq!(error, ForgeError::Conflict);
}

// Test 5: `page` and `per_page` are sent, and the walk stops at the first empty page (the stub counts requests).
#[tokio::test]
async fn paging_sends_page_and_stops_at_first_empty_page() {
    let stub = Stub::start(vec![
        Canned::new(200, &[], ISSUES),
        Canned::new(200, &[], ISSUES),
        Canned::new(200, &[], "[]"),
    ])
    .await;
    let page = forge_for(&stub).list_issues("example-org", "example-repo").await.unwrap();
    assert!(!page.truncated);
    assert_eq!(stub.request_count(), 3, "pages 1 and 2 are read, page 3 is empty and ends the walk");
    for (index, expected) in [(0, "page=1"), (1, "page=2"), (2, "page=3")] {
        let line = request_line(&stub, index);
        assert!(line.contains("per_page=100") && line.contains(expected), "request {index} was {line}");
    }
}

// Test 6: `MergeMethod::Merge` sends `Do: merge`, never `squash`. A break that maps Merge to squash fails here.
#[tokio::test]
async fn merge_method_merge_sends_do_merge() {
    let stub = Stub::start(vec![Canned::new(200, &[], MERGE_OK)]).await;
    let item = item_ref(ForgeItemKind::Pull, 21);
    forge_for(&stub).merge_pull(&item, MergeMethod::Merge).await.unwrap();
    let body = String::from_utf8(stub.bodies()[0].clone()).unwrap();
    assert!(body.contains("\"Do\":\"merge\""), "body was {body}");
    assert!(!body.contains("squash"), "body was {body}");
}
