//! Shared integration suite (PI8): one set of behaviour scenarios, run through the `Forge` trait against one adapter at
//! a time with its own fixtures (`tests/fixtures/<forge>/suite/`) and the local stub. The expected Rust values are the
//! same for every adapter; only the fixture files and the request script differ. No DNS lookup is ever attempted.
//! Also compiled as its own (empty) test target by cargo, and included by `suite_run.rs` as `mod suite;`.
#![allow(dead_code)] // each test target uses a different part of the helpers
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::io;
use std::net::IpAddr;

use dirigent_forge::Forge;
use dirigent_forge::ForgeToken;
use dirigent_forge::base_url::{Resolver, UrlPolicy, validate};
use dirigent_forge::client::ForgeClient;
use dirigent_forge::error::ForgeError;
use dirigent_forge::model::{CheckState, ForgeItemKind, ForgeRef, ItemState, MergeMethod};
use dirigent_types::{ForgeConfig, ForgeId, ForgeKind};

use crate::support::TOKEN;
use crate::support::stub::{Canned, Stub};

/// The scenarios every adapter must run, in order. `run` returns the names it executed; a test compares them with this.
pub const SCENARIOS: [&str; 14] = [
    "list_issues",
    "list_pulls",
    "get_issue",
    "get_pull",
    "list_checks",
    "merge_ok",
    "merge_conflict",
    "unauthorized",
    "not_found",
    "rate_limited",
    "truncated_paging",
    "empty_repository",
    "unicode_title",
    "server_error",
];

const OWNER: &str = "example-org";
const REPO: &str = "example-repo";
const TITLE_12: &str = "Export button does nothing on empty tables";
const TITLE_20: &str = "Add table export";
const TITLE_21: &str = "Draft: refactor export pipeline";
const TITLE_UNICODE: &str = "Tabellen-Export: Größe, Ümlaut ✓ 📊";
const ISSUE_12_UPDATED_MS: i64 = 1_795_166_100_000;
const PULL_20_UPDATED_MS: i64 = 1_795_593_600_000;
const PULL_21_UPDATED_MS: i64 = 1_795_696_200_000;
const MAX_PAGES: u32 = 10;

/// The adapter side of the suite: how to wrap a client, and the request script of `list_checks` in its own shape.
pub trait SuiteForge: Forge + Sized {
    /// The forge kind written into the configuration.
    const KIND: ForgeKind;
    /// Wraps a client built by the suite.
    fn wrap(client: ForgeClient) -> Self;
    /// The adapter's own answers for `list_checks`, in request order, read from the fixtures of `dir`.
    fn checks_script(dir: &str) -> Vec<Canned>;
}

/// Fails the test when a DNS lookup is attempted: every suite address is an IP literal on loopback.
struct PanicResolver;

impl Resolver for PanicResolver {
    fn resolve(&self, host: &str, _port: u16) -> Result<Vec<IpAddr>, io::Error> {
        panic!("the suite attempted a DNS lookup for {host}");
    }
}

/// Reads one fixture file of the suite: `tests/fixtures/<dir>/suite/<name>.json`.
#[must_use]
pub fn fixture(dir: &str, name: &str) -> String {
    let path = format!("{}/tests/fixtures/{dir}/suite/{name}.json", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"))
}

/// A 200 answer without headers.
#[must_use]
pub fn ok(body: &str) -> Canned {
    Canned::new(200, &[], body)
}

/// Starts the stub with `script`, validates its loopback address through the URL rules and builds the adapter.
async fn start<F: SuiteForge>(script: Vec<Canned>, max_pages: u32) -> (Stub, F) {
    let stub = Stub::start(script).await;
    let base = format!("http://127.0.0.1:{}/api/", stub.addr().port());
    let policy = UrlPolicy { allow_private_hosts: Vec::new(), allow_insecure_loopback: true };
    let resolved = validate(&base, &policy, &PanicResolver).expect("loopback stub passes the URL rules");
    let config = ForgeConfig {
        id: ForgeId::parse("stub").expect("valid forge id"),
        kind: F::KIND,
        base_url: base,
        allow_private_hosts: Vec::new(),
        allow_insecure_loopback: true,
        max_pages,
        has_token: true,
    };
    let client = ForgeClient::new(config, Some(ForgeToken::from(TOKEN)), resolved).expect("client builds");
    (stub, F::wrap(client))
}

fn item(kind: ForgeItemKind, number: u64) -> ForgeRef {
    ForgeRef {
        forge: ForgeId::parse("stub").expect("valid forge id"),
        owner: OWNER.to_owned(),
        repo: REPO.to_owned(),
        kind,
        number,
    }
}

/// Runs every scenario against the adapter `F` with the fixtures of `dir`, and returns the names it executed.
pub async fn run<F: SuiteForge>(dir: &str) -> Vec<&'static str> {
    let mut ran = Vec::new();
    list_issues::<F>(dir).await;
    ran.push("list_issues");
    list_pulls::<F>(dir).await;
    ran.push("list_pulls");
    get_issue::<F>(dir).await;
    ran.push("get_issue");
    get_pull::<F>(dir).await;
    ran.push("get_pull");
    list_checks::<F>(dir).await;
    ran.push("list_checks");
    merge_ok::<F>(dir).await;
    ran.push("merge_ok");
    merge_conflict::<F>(dir).await;
    ran.push("merge_conflict");
    unauthorized::<F>().await;
    ran.push("unauthorized");
    not_found::<F>().await;
    ran.push("not_found");
    rate_limited::<F>().await;
    ran.push("rate_limited");
    truncated_paging::<F>(dir).await;
    ran.push("truncated_paging");
    empty_repository::<F>().await;
    ran.push("empty_repository");
    unicode_title::<F>(dir).await;
    ran.push("unicode_title");
    server_error::<F>().await;
    ran.push("server_error");
    ran
}

async fn list_issues<F: SuiteForge>(dir: &str) {
    let (_stub, forge) = start::<F>(vec![ok(&fixture(dir, "issues")), ok("[]")], MAX_PAGES).await;
    let page = forge.list_issues(OWNER, REPO).await.expect("list issues");
    assert!(!page.truncated);
    assert_eq!(page.items.len(), 1, "pull requests must not appear among the issues");
    let issue = &page.items[0];
    assert_eq!(issue.number, 12);
    assert_eq!(issue.title, TITLE_12);
    assert_eq!(issue.state, ItemState::Open);
    assert_eq!(issue.author, "sample-user-a");
    assert_eq!(issue.updated_at_ms, ISSUE_12_UPDATED_MS);
    assert!(issue.url.contains("example-org/example-repo") && issue.url.ends_with("12"));
}

async fn list_pulls<F: SuiteForge>(dir: &str) {
    let (_stub, forge) = start::<F>(vec![ok(&fixture(dir, "pulls")), ok("[]")], MAX_PAGES).await;
    let page = forge.list_pulls(OWNER, REPO).await.expect("list pulls");
    assert!(!page.truncated);
    assert_eq!(page.items.len(), 2);
    let merged = &page.items[0];
    assert_eq!(merged.number, 20);
    assert_eq!(merged.title, TITLE_20);
    assert_eq!(merged.state, ItemState::Merged);
    assert!(!merged.draft);
    assert_eq!(merged.updated_at_ms, PULL_20_UPDATED_MS);
    let draft = &page.items[1];
    assert_eq!(draft.number, 21);
    assert_eq!(draft.title, TITLE_21);
    assert_eq!(draft.state, ItemState::Open);
    assert!(draft.draft);
    assert_eq!(draft.author, "sample-user-b");
    assert_eq!(draft.updated_at_ms, PULL_21_UPDATED_MS);
}

async fn get_issue<F: SuiteForge>(dir: &str) {
    let (_stub, forge) = start::<F>(vec![ok(&fixture(dir, "issue"))], MAX_PAGES).await;
    let issue = forge.get_issue(&item(ForgeItemKind::Issue, 12)).await.expect("get issue");
    assert_eq!(issue.number, 12);
    assert_eq!(issue.title, TITLE_12);
    assert_eq!(issue.state, ItemState::Open);
    assert_eq!(issue.updated_at_ms, ISSUE_12_UPDATED_MS);
}

async fn get_pull<F: SuiteForge>(dir: &str) {
    let (_stub, forge) = start::<F>(vec![ok(&fixture(dir, "pull"))], MAX_PAGES).await;
    let pull = forge.get_pull(&item(ForgeItemKind::Pull, 21)).await.expect("get pull");
    assert_eq!(pull.number, 21);
    assert_eq!(pull.title, TITLE_21);
    assert_eq!(pull.state, ItemState::Open);
    assert!(pull.draft);
    assert_eq!(pull.updated_at_ms, PULL_21_UPDATED_MS);
}

async fn list_checks<F: SuiteForge>(dir: &str) {
    let (_stub, forge) = start::<F>(F::checks_script(dir), MAX_PAGES).await;
    let checks = forge.list_checks(&item(ForgeItemKind::Pull, 21)).await.expect("list checks");
    let states: Vec<(&str, CheckState)> = checks.iter().map(|c| (c.name.as_str(), c.state)).collect();
    assert_eq!(
        states,
        vec![
            ("ci-build", CheckState::Success),
            ("ci-lint", CheckState::Neutral),
            ("ci-test", CheckState::Failure),
            ("ci-queued", CheckState::Pending),
        ]
    );
}

async fn merge_ok<F: SuiteForge>(dir: &str) {
    let (_stub, forge) = start::<F>(vec![ok(&fixture(dir, "merge_ok"))], MAX_PAGES).await;
    let outcome = forge.merge_pull(&item(ForgeItemKind::Pull, 21), MergeMethod::Squash).await.expect("merge");
    assert!(outcome.merged);
    assert_eq!(outcome.message, "Merged by the suite fixture");
}

async fn merge_conflict<F: SuiteForge>(dir: &str) {
    let (_stub, forge) =
        start::<F>(vec![Canned::new(405, &[], &fixture(dir, "merge_conflict"))], MAX_PAGES).await;
    let error = forge.merge_pull(&item(ForgeItemKind::Pull, 21), MergeMethod::Merge).await.unwrap_err();
    assert_eq!(error, ForgeError::Conflict);
}

async fn unauthorized<F: SuiteForge>() {
    let (_stub, forge) =
        start::<F>(vec![Canned::new(401, &[], "{\"message\":\"Bad credentials\"}")], MAX_PAGES).await;
    let error = forge.list_issues(OWNER, REPO).await.unwrap_err();
    assert_eq!(error, ForgeError::Unauthorized);
    let shown = format!("{error} {error:?}");
    assert!(!shown.contains(TOKEN), "the token must never appear in an error: {shown}");
}

async fn not_found<F: SuiteForge>() {
    let (_stub, forge) =
        start::<F>(vec![Canned::new(404, &[], "{\"message\":\"Not Found\"}")], MAX_PAGES).await;
    let error = forge.get_issue(&item(ForgeItemKind::Issue, 999)).await.unwrap_err();
    assert_eq!(error, ForgeError::NotFound);
}

async fn rate_limited<F: SuiteForge>() {
    // The stub repeats its last answer, so one 429 answers every attempt of the client's retry loop.
    let (_stub, forge) = start::<F>(vec![Canned::new(429, &[("Retry-After", "1")], "")], MAX_PAGES).await;
    let error = forge.list_issues(OWNER, REPO).await.unwrap_err();
    assert_eq!(error, ForgeError::RateLimited { retry_after_secs: Some(1) });
}

async fn truncated_paging<F: SuiteForge>(dir: &str) {
    // Two pages that both name a next page, with a page limit of two: the list must stop and say so.
    let body = fixture(dir, "issues");
    let next = || Canned::new(200, &[("Link", "<?page=2>; rel=\"next\""), ("X-Next-Page", "2")], &body);
    let (_stub, forge) = start::<F>(vec![next(), next(), ok("[]")], 2).await;
    let page = forge.list_issues(OWNER, REPO).await.expect("list issues");
    assert!(page.truncated, "the page limit was reached while the forge had more pages");
    assert_eq!(page.items.len(), 2);
}

async fn empty_repository<F: SuiteForge>() {
    let (_stub, forge) = start::<F>(vec![ok("[]")], MAX_PAGES).await;
    let issues = forge.list_issues(OWNER, REPO).await.expect("list issues");
    assert_eq!(issues.items.len(), 0);
    assert!(!issues.truncated);
    let (_stub, forge) = start::<F>(vec![ok("[]")], MAX_PAGES).await;
    let pulls = forge.list_pulls(OWNER, REPO).await.expect("list pulls");
    assert_eq!(pulls.items.len(), 0);
    assert!(!pulls.truncated);
}

async fn unicode_title<F: SuiteForge>(dir: &str) {
    let body = format!("[{}]", fixture(dir, "unicode_issue"));
    let (_stub, forge) = start::<F>(vec![ok(&body), ok("[]")], MAX_PAGES).await;
    let page = forge.list_issues(OWNER, REPO).await.expect("list issues");
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].title, TITLE_UNICODE);
}

async fn server_error<F: SuiteForge>() {
    let (_stub, forge) = start::<F>(vec![Canned::new(500, &[], "internal")], MAX_PAGES).await;
    let error = forge.list_issues(OWNER, REPO).await.unwrap_err();
    assert_eq!(error, ForgeError::Unexpected { status: 500 });
}
