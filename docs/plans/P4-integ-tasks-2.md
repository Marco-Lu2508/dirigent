# P4 integrations, tasks part 2: forge client and adapters

Design: [P4-integ.md](P4-integ.md) (D4 base URLs, D5 rate limits and pagination, D6 adapters). Rules: see
[tasks-1](P4-integ-tasks-1.md) "Rules for every task". Previous: [tasks-1](P4-integ-tasks-1.md) (PI0-PI2). Next:
[tasks-3](P4-integ-tasks-3.md) (PI10-PI14, forge server, UI, bridge). Tasks here: PI3-PI9.

Every adapter task reads only the `Forge` trait and `ForgeClient` API from PI3; no adapter edits the client.

## PI3 Forge client: pinned address, token bucket, backoff, pagination driver (Sonnet; M; wave 2; needs PI2)

Why Sonnet: the token bucket and retry loop are a concurrency core (shared per-forge state behind `tokio::sync::Mutex`).

Creates: `crates/dirigent-forge/src/client.rs`, `crates/dirigent-forge/src/bucket.rs`, `crates/dirigent-forge/src/paging.rs`,
`crates/dirigent-forge/tests/client.rs`, `crates/dirigent-forge/tests/support/mod.rs`, `crates/dirigent-forge/tests/support/stub.rs`.
Modifies: `crates/dirigent-forge/src/lib.rs` (declares `bucket`, `paging`; adds `pub trait Forge` skeleton with the seven methods
of D6 as `async fn` returning `ForgeError`), `crates/dirigent-forge/Cargo.toml` (adds the `reqwest` TLS feature only after
the registry check below), `Cargo.toml` (only if the TLS feature needs a workspace key line; otherwise untouched),
`Cargo.lock`.

Verify before writing (mark as `verify in PI3` if not checked): the `reqwest` 0.13 `ClientBuilder::resolve` and
`redirect(Policy::none())` signatures and the TLS feature name, in `/opt/data/.cargo/registry/src/*/reqwest-0.13.5/`.
Check `tokio::sync::Mutex` and `tokio::time::Instant` signatures in the tokio version the lock file pins.

Behaviour:
- `ForgeClient::new(cfg: ForgeConfig, token: Option<ForgeToken>, resolved: Resolved) -> Result<Self, ForgeError>`. Builds a
  `reqwest::Client` with `.resolve(host, resolved.addr)` (pins the address the validator checked, D4), `redirect(Policy::none())`,
  connect and total timeouts (10 s and 30 s), and no default headers other than `Accept` and `User-Agent: dirigent/<version>`.
- `Bucket`: token bucket, 5 requests/second, burst 10 (D5); `async fn take(&self)`. Cloneable handle around `Arc<Mutex<State>>`.
- Backoff: on `429` or `403` with `Retry-After` or `X-RateLimit-Reset`, the client waits up to 60 s and retries at most twice;
  a longer wait returns `RateLimited { retry_after_secs }`. Other `5xx` retry once with a 1 s delay.
- Status mapping: `401` Unauthorized, `403` Forbidden (when not rate-limited), `404` NotFound, `409` and `422` Conflict,
  other non-2xx `Unexpected { status }`, transport failures `Transport`. The body is dropped, never stored in an error.
- `paging::collect<T>(first_url, max_pages, next: impl Fn(&Response) -> Option<Url>, parse: impl Fn(&[u8]) -> Result<Vec<T>, ForgeError>) -> Result<Page<T>, ForgeError>`:
  stops at `max_pages` (already capped at 50 by PI0), sets `truncated: true` when a next page still exists, and returns
  `TooManyPages` only when `max_pages` is exceeded with `strict` set (the default is `truncated`).
- The `Authorization` header is built only inside `client.rs` from `ForgeToken::expose` and is never logged. Tracing spans
  record the forge id and the endpoint name.
- The client never follows a redirect and never builds a URL from user input: endpoints are an enum passed to adapters (D4).

Acceptance tests (stub listens on 127.0.0.1; the client is built with a `Resolved` whose `addr` is the stub address, which
is allowed only because the test calls `ForgeClient::new` directly, not the validator):

1. Bucket: 10 `take` calls with a paused clock (`tokio::time::pause`) finish immediately; the 11th waits about 200 ms.
2. A stub returning `429` with `Retry-After: 1` then `200` yields `Ok` and exactly two requests.
3. A stub returning `429` three times yields `RateLimited { retry_after_secs: Some(1) }` after exactly three requests.
4. `Location` redirect from the stub is not followed: the result is `Unexpected { status: 302 }`, and the stub saw one request.
5. Pagination: three pages linked with `X-Next-Page` (GitLab style) and `Link` (GitHub style) both collect all items;
   `max_pages = 2` gives `truncated: true` with two pages of items.
6. A `401` response body containing `test-token-0000` produces `Unauthorized`; `format!("{:?}", err)` does not contain the token.
7. The `Authorization` header arrives at the stub with the token, and a tracing capture of the whole run does not contain it.
8. `cargo clippy -p dirigent-forge --all-targets -- -D warnings`.
9. `[M]` log the `Authorization` header in the tracing span: test 7 fails.
10. `[M]` remove the bucket `take` call: test 1 fails (the 11th request returns at once, asserted by a call count).

Done when: tests 1-10 pass; gates for `dirigent-forge`. Model: Sonnet (concurrency core). Wave 2.

## PI4 GitHub adapter (Haiku; M; wave 3; needs PI3)

Creates: `crates/dirigent-forge/src/github/mod.rs`, `crates/dirigent-forge/src/github/map.rs`,
`crates/dirigent-forge/tests/github.rs`, `crates/dirigent-forge/tests/fixtures/github/{issues,pulls,pull_detail,check_runs,merge_ok,merge_conflict}.json`.
Modifies: `crates/dirigent-forge/src/lib.rs` (adds `pub struct GitHub` and `impl Forge for GitHub`, no other change).

Behaviour: endpoints as enum `GithubEndpoint { Issues, Pulls, Issue, Pull, Checks, Merge, Comment }` mapped to paths
`/repos/{owner}/{repo}/issues`, `/repos/{owner}/{repo}/pulls`, `/repos/{owner}/{repo}/pulls/{n}/merge`, and so on. Paging
via `Link` header (`rel="next"`). Mapping (`map.rs`): `state` open/closed; a merged pull has `merged_at` set and maps to
`ItemState::Merged`; `draft` maps to `PullSummary.draft`; `updated_at` (RFC 3339) to `updated_at_ms`; check runs come from
`/commits/{sha}/check-runs` with `status` and `conclusion` mapped to `CheckState` (`completed` + `success` = Success;
`neutral`, `skipped` = Neutral; `cancelled` = Cancelled; `failure`, `timed_out`, `action_required` = Failure; otherwise Pending).
Pull requests returned by the issues endpoint (`pull_request` key) are filtered out of `list_issues`.

Acceptance tests (the shared suite of PI8 is the main test; these are GitHub-specific):

1. `list_issues` on `issues.json` (two issues, one with `pull_request` key) returns one issue; the pull is absent.
2. `list_pulls` maps a merged pull (`merged_at` set) to `ItemState::Merged` and a draft pull to `draft: true`.
3. `list_checks` maps every `conclusion` value listed above (one fixture entry each) to the expected `CheckState`.
4. `merge_pull` with `merge_ok.json` gives `MergeOutcome { merged: true, .. }`; `merge_conflict.json` (HTTP 405) gives `Conflict`.
5. Every fixture passes the synthetic-data guard of PI9 (no `https://github.com/` outside `example-org/example-repo`).
6. `[M]` map `merged_at` to `ItemState::Closed`: test 2 fails.

Done when: tests pass; gates for `dirigent-forge`. Model: Haiku. Wave 3.

## PI5 GitLab adapter (Haiku; M; wave 3; needs PI3)

Creates: `crates/dirigent-forge/src/gitlab/mod.rs`, `crates/dirigent-forge/src/gitlab/map.rs`, `crates/dirigent-forge/tests/gitlab.rs`,
`crates/dirigent-forge/tests/fixtures/gitlab/{issues,merge_requests,mr_detail,pipelines,merge_ok,merge_conflict}.json`.
Modifies: `crates/dirigent-forge/src/lib.rs` (adds `pub struct GitLab` and `impl Forge for GitLab`).

Behaviour: project path is URL-encoded (`owner%2Frepo`) and built by the adapter only. Endpoints: `/api/v4/projects/{id}/issues`,
`/merge_requests`, `/merge_requests/{iid}/merge`, `/pipelines?sha=`, and the jobs endpoint for check runs. Paging via `X-Next-Page`
(D5). `merge_request` mapping: `state` `opened` = Open, `closed` = Closed, `merged` = Merged; `draft` (or `work_in_progress`
fallback) to `draft`; `updated_at` to `updated_at_ms`. Pipeline jobs map `status`: `success` = Success, `failed` = Failure,
`canceled` = Cancelled, `skipped` = Neutral, `manual` = Pending, others Pending. `merge_pull` sends `squash` or
`should_remove_source_branch` only from `MergeMethod`.

Acceptance tests:

1. `list_pulls` (`merge_requests.json`) returns MRs with `state` mapped as above; `work_in_progress: true` sets `draft: true`.
2. `list_issues` for a project id with `%2F` in the path encodes the path once (fixture asserts the stub saw `owner%2Frepo`).
3. `list_checks` maps every job status above to the expected `CheckState`.
4. `merge_pull` with `merge_ok.json` gives `merged: true`; with `merge_conflict.json` (HTTP 405) gives `Conflict`.
5. Paging via `X-Next-Page` over three stub pages collects all items; an empty header ends the loop.
6. `[M]` encode the project path twice: test 2 fails.

Done when: tests pass; gates for `dirigent-forge`. Model: Haiku. Wave 3.

## PI6 Gitea adapter, shared mapper (Haiku; M; wave 3; needs PI3)

Creates: `crates/dirigent-forge/src/gitea/mod.rs`, `crates/dirigent-forge/src/gitea/map.rs`, `crates/dirigent-forge/tests/gitea.rs`,
`crates/dirigent-forge/tests/fixtures/gitea/{issues,pulls,pull_detail,commit_statuses,merge_ok,merge_conflict}.json`.
Modifies: `crates/dirigent-forge/src/lib.rs` (adds `pub struct Gitea`, `impl Forge for Gitea`).
`crates/dirigent-forge/src/gitea/map.rs` is `pub(crate)` so PI7 reuses it.

Behaviour: sub-path base URL works through the endpoint prefix (`{base}/api/v1/...`; the base path from PI2 is kept, D4). Paging
with `page` and `per_page` (max 100) until an empty page or `max_pages`. Check runs come from
`/repos/{owner}/{repo}/commits/{sha}/statuses` (commit statuses, Gitea style) mapped as `success` = Success, `failure` and
`error` = Failure, `warning` = Neutral, `pending` = Pending. Pull `state` `open`/`closed`; `merged: true` = Merged.
`merge_pull` posts `Do` with `merge`, `squash` or `rebase`.

Acceptance tests:

1. A base URL `https://gitea.example.org/gitea/` (validator output from PI2) gives API paths under `/gitea/api/v1/`.
2. `list_pulls` maps `merged: true` to `ItemState::Merged`.
3. `list_checks` maps every status above.
4. `merge_pull` with `merge_ok.json` gives `merged: true`; a 409 from `merge_conflict.json` gives `Conflict`.
5. `page` and `per_page` are sent, and the loop stops at the first empty page (stub counts requests).
6. `[M]` send `Do: squash` for `MergeMethod::Merge`: a test asserting the body fails.

Done when: tests pass; gates for `dirigent-forge`. Model: Haiku. Wave 3.

## PI7 Forgejo adapter (Haiku; S; wave 4; needs PI6)

Creates: `crates/dirigent-forge/src/forgejo/mod.rs`, `crates/dirigent-forge/src/forgejo/map.rs`,
`crates/dirigent-forge/tests/forgejo.rs`, `crates/dirigent-forge/tests/fixtures/forgejo/{issues,pulls,merge_ok}.json`.
Modifies: `crates/dirigent-forge/src/lib.rs` (adds `pub struct Forgejo`, `impl Forge for Forgejo`).

Behaviour: `map.rs` re-exports the Gitea mapper and overrides only the status mapping where Forgejo's fixture differs
(the fixture decides; if no difference exists, the module is a thin re-export with a `//!` note stating why, so later divergence
stays local, D6). Checks use the same commit status endpoint.

Acceptance tests:

1. The shared suite (PI8) passes for `Forgejo` with the Forgejo fixtures.
2. `list_pulls` on `pulls.json` gives the same `ItemState` mapping as Gitea for the same synthetic data.
3. `[M]` point `Forgejo::checks` at the GitHub endpoint: test 1 fails.

Done when: tests pass; gates for `dirigent-forge`. Model: Haiku. Wave 4.

## PI8 Shared integration suite (Haiku; M; wave 4; needs PI4, PI5, PI6, PI7)

Creates: `crates/dirigent-forge/tests/suite.rs` (the one suite, generic over `F: Forge`), `crates/dirigent-forge/tests/suite_run.rs`
(four calls: `suite::run::<GitHub>("github")`, `::<GitLab>`, `::<Gitea>`, `::<Forgejo>`).

Behaviour: `suite::run<F>(fixture_dir)` runs the same scenarios against each adapter's own fixtures and stub:
- list issues, list pulls (open, merged, draft), get issue, get pull, list checks, merge success, merge conflict (`Conflict`),
  unauthorized (`Unauthorized`, token redacted), not found (`NotFound`), rate limited (`RateLimited`), truncated paging
  (`truncated: true`), empty repository, unicode title, and a 500 that is `Unexpected { status: 500 }`.
- The same set of expected outputs for all four adapters is asserted with the same Rust values; only fixtures differ.

Acceptance tests:

1. `cargo test -p dirigent-forge --test suite_run` runs 4 suites with 14 scenarios each (56 scenario runs) and passes.
2. Every scenario runs against the stub only (no DNS, asserted by a resolver that panics when called).
3. A test lists the scenario names and fails if a scenario is missing for one of the four forges.
4. `[M]` skip the `truncated` scenario for `GitLab`: test 3 fails.

Done when: tests pass; gates for `dirigent-forge`. Model: Haiku. Wave 4.

## PI9 Write actions and synthetic-data guard (Haiku; S; wave 4; needs PI4, PI5, PI6, PI7)

Creates: `crates/dirigent-forge/tests/synthetic_guard.rs`, `crates/dirigent-forge/tests/write_actions.rs`.
Modifies: `crates/dirigent-forge/src/{github,gitlab,gitea,forgejo}/mod.rs` (implements `merge_pull` and `create_comment` for
each, the only write methods; they are called only from the server's explicit user action path, PI11).

Behaviour:
- `create_comment(ForgeRef, body: &str) -> Result<(), ForgeError>`: rejects bodies over 65,536 bytes with
  `Malformed { field: "body" }` before any request.
- `merge_pull` is never called by polling or pickup code (PI12, PI14); the guard is the server routing only.
- `synthetic_guard.rs` walks `tests/fixtures/**/*.json` and fails if any file contains `https://github.com/`, `https://gitlab.com/`,
  or a host name outside `example.org`, except `html_url` values under `example-org/example-repo`.

Acceptance tests:

1. A 65,537-byte body gives `Malformed { field: "body" }` and the stub saw zero requests.
2. A 65,536-byte body is sent once.
3. `synthetic_guard` passes on the committed fixtures.
4. Add a fixture containing `https://gitlab.com/someone` in a temp copy: the guard fails with the file name.
5. `[M]` remove the body size check: test 1 fails.

Done when: tests pass; gates for `dirigent-forge`. Model: Haiku. Wave 4.

## Part 2 notes

- Open for part 5: the wave table and file ownership cover PI3-PI9 too (see [tasks-5](P4-integ-tasks-5.md)).
- A fixture that cannot be written from the public API shape is a blocker, reported to the parent; the builder does not invent one.
