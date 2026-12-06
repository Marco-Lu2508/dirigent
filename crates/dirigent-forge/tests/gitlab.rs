#![allow(clippy::expect_used, clippy::unwrap_used)]

//! GitLab adapter acceptance tests (PI5): merge request and issue mapping, the pipeline job states, the merge outcomes,
//! the one-time encoding of the project path, and `X-Next-Page` paging. All requests go to the local stub.

mod support;

use dirigent_forge::Forge;
use dirigent_forge::error::ForgeError;
use dirigent_forge::gitlab::GitlabForge;
use dirigent_forge::model::{CheckState, ForgeId, ForgeItemKind, ForgeRef, ItemState, MergeMethod};
use support::client_for;
use support::stub::{Canned, Stub};

const ISSUES: &str = include_str!("fixtures/gitlab/issues.json");
const MERGE_REQUESTS: &str = include_str!("fixtures/gitlab/merge_requests.json");
const MR_DETAIL: &str = include_str!("fixtures/gitlab/mr_detail.json");
const PIPELINES: &str = include_str!("fixtures/gitlab/pipelines.json");
const JOBS: &str = include_str!("fixtures/gitlab/jobs.json");
const MERGE_OK: &str = include_str!("fixtures/gitlab/merge_ok.json");
const MERGE_CONFLICT: &str = include_str!("fixtures/gitlab/merge_conflict.json");

/// Fixture count cap: the page limit is large enough that no fixture list is truncated.
const MAX_PAGES: u32 = 10;

fn forge_for(stub: &Stub) -> GitlabForge {
    GitlabForge::new(client_for(stub, MAX_PAGES))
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

/// Request line of the n-th request seen by the stub, for example `GET /api/projects/o%2Fr/issues?per_page=100 HTTP/1.1`.
fn request_line(stub: &Stub, index: usize) -> String {
    stub.requests()[index].lines().next().unwrap_or_default().to_owned()
}

// Test 1: merge requests map `opened`, `merged` and `closed`; `work_in_progress: true` sets `draft: true`.
#[tokio::test]
async fn list_pulls_maps_states_and_work_in_progress() {
    let stub = Stub::start(vec![Canned::new(200, &[], MERGE_REQUESTS)]).await;
    let page = forge_for(&stub).list_pulls("example-org", "example-repo").await.unwrap();
    assert!(!page.truncated);
    let states: Vec<(u64, ItemState, bool)> =
        page.items.iter().map(|p| (p.number, p.state, p.draft)).collect();
    assert_eq!(
        states,
        vec![(31, ItemState::Open, false), (32, ItemState::Merged, false), (33, ItemState::Closed, true)]
    );
    assert_eq!(page.items[0].updated_at_ms, 1_796_205_600_000);
}

// Test 2: a project path with `/` is sent as one segment, encoded once: `owner%2Frepo`.
#[tokio::test]
async fn list_issues_encodes_project_path_once() {
    let stub = Stub::start(vec![Canned::new(200, &[], ISSUES)]).await;
    let page = forge_for(&stub).list_issues("example-org", "example-repo").await.unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].number, 7);
    assert_eq!(page.items[0].author, "sample-user-a");
    let line = request_line(&stub, 0);
    assert!(
        line.starts_with("GET /api/projects/example-org%2Fexample-repo/issues?per_page=100 "),
        "request was {line}"
    );
}

// Hostile names cannot leave the project segment: separators, query and fragment characters and percent signs are
// encoded, and `.` / `..` are refused before any request.
#[tokio::test]
async fn hostile_names_stay_inside_the_project_segment() {
    let cases = [
        ("owner", "x?y", "/api/projects/owner%2Fx%3Fy/issues?per_page=100"),
        ("owner", "x#y", "/api/projects/owner%2Fx%23y/issues?per_page=100"),
        ("owner", "p%2fq", "/api/projects/owner%2Fp%252fq/issues?per_page=100"),
    ];
    for (owner, repo, expected) in cases {
        let stub = Stub::start(vec![Canned::new(200, &[], "[]")]).await;
        forge_for(&stub).list_issues(owner, repo).await.unwrap();
        let line = request_line(&stub, 0);
        assert!(line.starts_with(&format!("GET {expected} ")), "owner {owner:?} repo {repo:?} gave {line}");
    }
    for (owner, repo) in [("..", "repo"), (".", "repo"), ("owner", ".."), ("owner", "."), ("", "repo")] {
        let stub = Stub::start(vec![Canned::new(200, &[], "[]")]).await;
        let error = forge_for(&stub).list_issues(owner, repo).await.unwrap_err();
        assert!(matches!(error, ForgeError::Malformed { .. }), "owner {owner:?} repo {repo:?}");
        assert_eq!(stub.request_count(), 0);
    }
}

// Test 3: every job status of the D6 table maps to the expected CheckState. The jobs come from the newest pipeline
// of the head commit.
#[tokio::test]
async fn list_checks_maps_every_job_status() {
    let stub = Stub::start(vec![
        Canned::new(200, &[], MR_DETAIL),
        Canned::new(200, &[], PIPELINES),
        Canned::new(200, &[], JOBS),
    ])
    .await;
    let item = item_ref("example-org", "example-repo", ForgeItemKind::Pull, 31);
    let checks = forge_for(&stub).list_checks(&item).await.unwrap();
    let states: Vec<(&str, CheckState)> = checks.iter().map(|c| (c.name.as_str(), c.state)).collect();
    assert_eq!(
        states,
        vec![
            ("job-build", CheckState::Success),
            ("job-lint", CheckState::Neutral),
            ("job-docs", CheckState::Cancelled),
            ("job-test", CheckState::Failure),
            ("job-deploy", CheckState::Pending),
            ("job-queued", CheckState::Pending),
            ("job-running", CheckState::Pending),
            ("job-created", CheckState::Pending),
        ]
    );
    assert!(request_line(&stub, 1).contains("/pipelines?sha=a1b2c3d4e5f60718293a4b5c6d7e8f9012345678"));
    assert!(
        request_line(&stub, 2)
            .starts_with("GET /api/projects/example-org%2Fexample-repo/pipelines/5501/jobs")
    );
}

// Test 4a: a merged answer gives merged: true and sends `squash` only for the squash method.
#[tokio::test]
async fn merge_pull_success() {
    let stub = Stub::start(vec![Canned::new(200, &[], MERGE_OK)]).await;
    let item = item_ref("example-org", "example-repo", ForgeItemKind::Pull, 31);
    let outcome = forge_for(&stub).merge_pull(&item, MergeMethod::Squash).await.unwrap();
    assert!(outcome.merged);
    assert_eq!(outcome.message, "Merged by the sample user");
    let body = String::from_utf8(stub.bodies()[0].clone()).unwrap();
    assert!(body.contains("\"squash\":true"), "body was {body}");
    assert!(
        request_line(&stub, 0)
            .starts_with("PUT /api/projects/example-org%2Fexample-repo/merge_requests/31/merge ")
    );
}

// Test 4b: HTTP 405 on merge is Conflict.
#[tokio::test]
async fn merge_pull_conflict_is_conflict() {
    let stub = Stub::start(vec![Canned::new(405, &[], MERGE_CONFLICT)]).await;
    let item = item_ref("example-org", "example-repo", ForgeItemKind::Pull, 31);
    let error = forge_for(&stub).merge_pull(&item, MergeMethod::Merge).await.unwrap_err();
    assert_eq!(error, ForgeError::Conflict);
}

// Test 5: three pages linked by `X-Next-Page` are all collected; an empty header on the last page ends the walk.
#[tokio::test]
async fn paging_follows_x_next_page_until_empty() {
    let stub = Stub::start(vec![
        Canned::new(200, &[("X-Next-Page", "2")], ISSUES),
        Canned::new(200, &[("X-Next-Page", "3")], ISSUES),
        Canned::new(200, &[("X-Next-Page", "")], ISSUES),
    ])
    .await;
    let page = forge_for(&stub).list_issues("example-org", "example-repo").await.unwrap();
    assert!(!page.truncated);
    assert_eq!(page.items.len(), 3);
    assert_eq!(stub.request_count(), 3);
    assert!(request_line(&stub, 1).contains("page=2"), "second request was {}", request_line(&stub, 1));
    assert!(request_line(&stub, 2).contains("page=3"), "third request was {}", request_line(&stub, 2));
}

// Every fixture stays on the synthetic example project.
#[test]
fn fixtures_use_only_the_example_project() {
    for body in [ISSUES, MERGE_REQUESTS, MR_DETAIL, PIPELINES, JOBS, MERGE_OK, MERGE_CONFLICT] {
        let mut rest = body;
        while let Some(pos) = rest.find("https://gitlab.com/") {
            let after = &rest[pos + "https://gitlab.com/".len()..];
            assert!(after.starts_with("example-org/example-repo/"), "non-synthetic URL in fixture");
            rest = after;
        }
    }
}
