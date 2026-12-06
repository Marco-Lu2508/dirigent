#![allow(clippy::expect_used, clippy::unwrap_used)]

//! GitHub adapter acceptance tests (PI4): list and item mapping, check-run states, merge outcomes, path encoding of
//! user input, and tolerance of unknown, missing and malformed JSON. All requests go to the local stub.

mod support;

use dirigent_forge::Forge;
use dirigent_forge::error::ForgeError;
use dirigent_forge::github::GithubForge;
use dirigent_forge::model::{CheckState, ForgeId, ForgeItemKind, ForgeRef, ItemState, MergeMethod};
use support::client_for;
use support::stub::{Canned, Stub};

const ISSUES: &str = include_str!("fixtures/github/issues.json");
const PULLS: &str = include_str!("fixtures/github/pulls.json");
const PULL_DETAIL: &str = include_str!("fixtures/github/pull_detail.json");
const CHECK_RUNS: &str = include_str!("fixtures/github/check_runs.json");
const MERGE_OK: &str = include_str!("fixtures/github/merge_ok.json");
const MERGE_CONFLICT: &str = include_str!("fixtures/github/merge_conflict.json");

/// Fixture count cap: the page limit is large enough that no fixture list is truncated.
const MAX_PAGES: u32 = 10;

fn forge_for(stub: &Stub) -> GithubForge {
    GithubForge::new(client_for(stub, MAX_PAGES))
}

fn item_ref(owner: &str, repo: &str, kind: ForgeItemKind, number: u64) -> ForgeRef {
    ForgeRef {
        forge: ForgeId::parse("stub").expect("valid forge id"),
        owner: owner.to_owned(),
        repo: repo.to_owned(),
        kind,
        number,
    }
}

/// Request line of the n-th request seen by the stub, for example `GET /api/repos/o/r/issues?per_page=100 HTTP/1.1`.
fn request_line(stub: &Stub, index: usize) -> String {
    stub.requests()[index].lines().next().unwrap_or_default().to_owned()
}

// Test 1: list_issues drops the entry that carries the `pull_request` key.
#[tokio::test]
async fn list_issues_drops_pull_requests() {
    let stub = Stub::start(vec![Canned::new(200, &[], ISSUES)]).await;
    let page = forge_for(&stub).list_issues("example-org", "example-repo").await.unwrap();
    assert!(!page.truncated);
    assert_eq!(page.items.len(), 1, "the pull request entry must be absent");
    assert_eq!(page.items[0].number, 12);
    assert_eq!(page.items[0].state, ItemState::Open);
    assert_eq!(page.items[0].author, "sample-user-a");
}

// Test 2: a merged pull (merged_at set) is Merged; a draft pull carries draft: true.
#[tokio::test]
async fn list_pulls_maps_merged_and_draft() {
    let stub = Stub::start(vec![Canned::new(200, &[], PULLS)]).await;
    let page = forge_for(&stub).list_pulls("example-org", "example-repo").await.unwrap();
    assert_eq!(page.items.len(), 2);
    let merged = &page.items[0];
    assert_eq!(merged.number, 20);
    assert_eq!(merged.state, ItemState::Merged);
    assert!(!merged.draft);
    let draft = &page.items[1];
    assert_eq!(draft.number, 21);
    assert_eq!(draft.state, ItemState::Open);
    assert!(draft.draft);
}

// Test 3: every conclusion value of the D6 table, one fixture entry each, maps to the expected CheckState.
#[tokio::test]
async fn list_checks_maps_every_conclusion() {
    let stub = Stub::start(vec![Canned::new(200, &[], PULL_DETAIL), Canned::new(200, &[], CHECK_RUNS)]).await;
    let item = item_ref("example-org", "example-repo", ForgeItemKind::Pull, 21);
    let checks = forge_for(&stub).list_checks(&item).await.unwrap();
    let states: Vec<(&str, CheckState)> = checks.iter().map(|c| (c.name.as_str(), c.state)).collect();
    assert_eq!(
        states,
        vec![
            ("ci-build", CheckState::Success),
            ("ci-lint", CheckState::Neutral),
            ("ci-docs", CheckState::Neutral),
            ("ci-cancelled", CheckState::Cancelled),
            ("ci-test", CheckState::Failure),
            ("ci-timeout", CheckState::Failure),
            ("ci-approval", CheckState::Failure),
            ("ci-queued", CheckState::Pending),
            ("ci-running", CheckState::Pending),
            ("ci-unknown", CheckState::Pending),
        ]
    );
    // The check runs are read at the head commit of the pull request.
    assert!(request_line(&stub, 1).contains("/commits/a1b2c3d4e5f60718293a4b5c6d7e8f9012345678/check-runs"));
}

// Test 4a: a merged answer gives merged: true.
#[tokio::test]
async fn merge_pull_success() {
    let stub = Stub::start(vec![Canned::new(200, &[], MERGE_OK)]).await;
    let item = item_ref("example-org", "example-repo", ForgeItemKind::Pull, 21);
    let outcome = forge_for(&stub).merge_pull(&item, MergeMethod::Squash).await.unwrap();
    assert!(outcome.merged);
    assert_eq!(outcome.message, "Pull Request successfully merged");
    let body = String::from_utf8(stub.bodies()[0].clone()).unwrap();
    assert!(body.contains("\"merge_method\":\"squash\""), "body was {body}");
    assert!(request_line(&stub, 0).starts_with("PUT /api/repos/example-org/example-repo/pulls/21/merge "));
}

// Test 4b: HTTP 405 on merge is Conflict.
#[tokio::test]
async fn merge_pull_conflict_is_conflict() {
    let stub = Stub::start(vec![Canned::new(405, &[], MERGE_CONFLICT)]).await;
    let item = item_ref("example-org", "example-repo", ForgeItemKind::Pull, 21);
    let error = forge_for(&stub).merge_pull(&item, MergeMethod::Merge).await.unwrap_err();
    assert_eq!(error, ForgeError::Conflict);
}

// Test 5: every fixture stays on the synthetic example repository.
#[test]
fn fixtures_use_only_the_example_repository() {
    for body in [ISSUES, PULLS, PULL_DETAIL, CHECK_RUNS, MERGE_OK, MERGE_CONFLICT] {
        let mut rest = body;
        while let Some(pos) = rest.find("https://github.com/") {
            let after = &rest[pos + "https://github.com/".len()..];
            assert!(after.starts_with("example-org/example-repo/"), "non-synthetic URL in fixture");
            rest = after;
        }
    }
}

// Names of owner and repo are single path segments: separators, query and fragment characters and percent signs are
// encoded, so they cannot leave the repository path.
#[tokio::test]
async fn hostile_names_stay_inside_the_repository_path() {
    let cases = [
        ("a/b", "repo", "/api/repos/a%2Fb/repo/issues?per_page=100"),
        ("owner", "x?y", "/api/repos/owner/x%3Fy/issues?per_page=100"),
        ("owner", "x#y", "/api/repos/owner/x%23y/issues?per_page=100"),
        ("owner", "p%2fq", "/api/repos/owner/p%252fq/issues?per_page=100"),
    ];
    for (owner, repo, expected) in cases {
        let stub = Stub::start(vec![Canned::new(200, &[], "[]")]).await;
        forge_for(&stub).list_issues(owner, repo).await.unwrap();
        let line = request_line(&stub, 0);
        assert!(line.starts_with(&format!("GET {expected} ")), "owner {owner:?} repo {repo:?} gave {line}");
    }
}

// `.` and `..` would address the parent of the repository path: refused before any request is sent.
#[tokio::test]
async fn dot_segments_are_refused_before_sending() {
    for (owner, repo) in [("..", "repo"), (".", "repo"), ("owner", ".."), ("owner", "."), ("", "repo")] {
        let stub = Stub::start(vec![Canned::new(200, &[], "[]")]).await;
        let error = forge_for(&stub).list_issues(owner, repo).await.unwrap_err();
        assert!(matches!(error, ForgeError::Malformed { .. }), "owner {owner:?} repo {repo:?}");
        assert_eq!(stub.request_count(), 0);
    }
}

// Unknown fields are ignored and missing optional fields default.
#[tokio::test]
async fn unknown_fields_ignored_and_optional_defaults() {
    let body = r#"[{"number": 5, "state": "open", "html_url": "https://github.com/example-org/example-repo/issues/5",
        "updated_at": "2026-12-01T00:00:00Z", "surprise": {"nested": true}}]"#;
    let stub = Stub::start(vec![Canned::new(200, &[], body)]).await;
    let page = forge_for(&stub).list_issues("example-org", "example-repo").await.unwrap();
    assert_eq!(page.items[0].title, "");
    assert_eq!(page.items[0].author, "");
}

// A malformed body and a missing required field are Malformed, never a panic.
#[tokio::test]
async fn malformed_bodies_are_malformed_errors() {
    let not_json = Stub::start(vec![Canned::new(200, &[], "not json")]).await;
    let error = forge_for(&not_json).list_issues("example-org", "example-repo").await.unwrap_err();
    assert!(matches!(error, ForgeError::Malformed { .. }));

    let no_state = r#"{"number": 1, "html_url": "https://github.com/example-org/example-repo/pull/1", "updated_at": "2026-12-01T00:00:00Z"}"#;
    let missing = Stub::start(vec![Canned::new(200, &[], no_state)]).await;
    let item = item_ref("example-org", "example-repo", ForgeItemKind::Issue, 1);
    let error = forge_for(&missing).get_issue(&item).await.unwrap_err();
    assert_eq!(error, ForgeError::Malformed { field: "state" });
}
