# P4 integrations, tasks part 1: contracts and forge crate

Design: [P4-integ.md](P4-integ.md) (D1-D13, layout, routes). Tasks: this file (PI0-PI2, contracts and URL rules),
[tasks-2](P4-integ-tasks-2.md) (PI3-PI9, forge client and adapters), [tasks-3](P4-integ-tasks-3.md) (PI10-PI14, forge
server, UI, MA-04 bridge), [tasks-4](P4-integ-tasks-4.md) (PI15-PI20, CLI), [tasks-5](P4-integ-tasks-5.md) (PI21-PI25,
usage, then the wave table, file ownership and open questions).

## Rules for every task

- Follow [../../AGENTS.md](../../AGENTS.md) and `/opt/data/projects/BUILDER-BRIEF.md` (environment prefix, batch mode,
  scratch directory `/opt/data/cache/scratch/<task-id>/`, mutation runs, gates). Branch `feat/PI<n>-<slug>`,
  Conventional Commit naming the task, for example `feat(forge): base URL validator (PI2)`.
- Feature IDs: FORGE-01 (PI0-PI14), PLAT-04 (PI0, PI15-PI20), USE-01 (PI0, PI21-PI25).
- Tests never use the network. Forge tests run against recorded fixtures served by a local `wiremock`-style stub inside
  the test (no new crate: a `std::net::TcpListener` stub in `dirigent-forge/tests/support/`). The stub listens on
  127.0.0.1, so tests for the SSRF rules call the validator with a fake resolver, not with the stub.
- Fixtures are synthetic JSON written by hand from the public API shapes; no response from a real forge, no real user
  name, no real host name. A test fails if a fixture contains the string `https://github.com/` outside the
  `html_url` fields of synthetic repositories `example-org/example-repo`.
- Tokens in tests are the literal `test-token-0000`; the redaction test (PI1 test 4) asserts it never appears in
  `Debug`, `Display` or a captured tracing buffer.
- Source files under 300 lines, one write call under 200 lines, no `unwrap`/`expect` outside tests, every public item
  documented, no blocking call on the runtime (`spawn_blocking` for resolution in server code).
- Models: Haiku unless marked Sonnet (protocol or concurrency core). Sizes: S up to 300 changed lines, M up to 700, L up
  to 1,200; none exceeds 1,500.
- **Mutation test:** a numbered test marked `[M]` states the deliberate break; the builder applies it once, sees the test
  fail, restores, and says so in the final answer.
- A task that needs a file it does not own stops and reports; it never edits it.
- Dependencies (checked in the workspace `Cargo.toml` at a067fea): present: `reqwest` 0.13.5 (`default-features = false`,
  `cookies`, `json`; no TLS feature line is visible, so PI3 verifies the TLS feature in the registry source before adding
  it), `thiserror`, `clap`, `tokio-tungstenite`, `zeroize`. Not present: `url`, `wiremock`. New workspace key lines are
  added only by the task named in the table.

## PI0 Contract additions (Sonnet; L; wave 0; needs: none)

Creates: `crates/dirigent-types/src/forge.rs`, `crates/dirigent-types/src/usage.rs`, `crates/dirigent-types/src/cli.rs`,
`crates/dirigent-types/tests/p4_integ.rs`, `crates/dirigent-types/tests/golden_integ/*.json` (one file per type in test 2),
`crates/dirigent-protocol/src/api/forge.rs`, `crates/dirigent-protocol/src/api/usage.rs`.
Modifies: `crates/dirigent-types/src/{lib,settings,settings_patch}.rs`, `crates/dirigent-protocol/src/{api,routes}.rs`,
`crates/dirigent-ui/src/state.rs` (one arm `GlobalEvent::Forge(_) | GlobalEvent::Usage(_) => {}` in `apply_global`,
replaced by PI11 and PI20), `docs/ARCHITECTURE.md` (crate row `dirigent-forge`, row `dirigent-cli` already present;
section 2 note: forge clients live in `dirigent-forge`), `Cargo.lock`.

Behaviour: types of section 3 (Protocol) of the design's layout table and of [P4-integ.md](P4-integ.md) section 3:
- `ForgeKind { GitHub, GitLab, Gitea, Forgejo }`, serde `snake_case`.
- `ForgeRef { forge: ForgeId, owner: String, repo: String, kind: ForgeItemKind, number: u64 }`, `ForgeItemKind { Issue, Pull }`.
- `ForgeId(String)`: 1 to 32 characters of `[a-z0-9-]`, validated in `Deserialize`.
- `ForgeConfig { id, kind, base_url: String, allow_private_hosts: Vec<String>, allow_insecure_loopback: bool,
  max_pages: u32 (default 10, cap 50), has_token: bool }`. The browser gets `has_token`, never a token; there is no token
  field in any serialised type.
- `IssueSummary`, `PullSummary { number, title, state: ItemState, author, updated_at_ms, url, draft: bool }`,
  `ItemState { Open, Closed, Merged }`, `CheckState { Pending, Success, Failure, Neutral, Cancelled }`,
  `CheckRun { name, state, url: Option<String> }`, `MergeMethod { Merge, Squash, Rebase }`, `MergeOutcome { merged, message }`.
- `ForgeSettings { forges: Vec<ForgeConfig>, poll_interval_secs: u64 (default 300, minimum 60) }` as `Settings.forge`
  with `#[serde(default)]`.
- Usage: `UsageGroup { Project, Agent, Model, Session }`, `UsageBucket { key, label, input, output, cache_read,
  cache_write, cost_micros: Option<i64>, sessions: u32 }`, `UsageSummary { from_day, to_day, totals: UsageBucket,
  cache_hit_rate_permille: u32, price_list_as_of: String, unpriced_models: Vec<String>, groups: Vec<UsageBucket> }`,
  `HeatmapCell { day: String, tokens: u64 }`, `UsageQuery { from_day, to_day, group: Option<UsageGroup> }`.
  Costs are integer micro-dollars; never floats on the wire.
- CLI: `AskRequest { agent: String, prompt: String, session: Option<String>, model: Option<String> }`,
  `AskResponse { session: String, turn: String }`, `EventEnvelope` is the existing `dirigent-protocol::ws` event (no new
  event type).
- Routes (constants, doc comments name body and response; all under `/api/v1/`): `FORGE_LIST` `/forge/list`,
  `FORGE_ADD` `/forge/add`, `FORGE_REMOVE` `/forge/remove`, `FORGE_TOKEN_SET` `/forge/token/set`, `FORGE_ISSUES`
  `/forge/issues/list`, `FORGE_PULLS` `/forge/pulls/list`, `FORGE_CHECKS` `/forge/checks/list`, `FORGE_MERGE`
  `/forge/pulls/merge`, `FORGE_TO_TASK` `/forge/to-task`, `USAGE_SUMMARY` `/usage/summary`, `USAGE_HEATMAP`
  `/usage/heatmap`, `USAGE_BREAKDOWN` `/usage/breakdown`, `CLI_ASK` `/cli/ask`. Routes for attach reuse the existing
  WebSocket route; no new constant.

Acceptance tests:

1. Every new type round-trips through `serde_json` (`p4_integ.rs`, one `round_trip` call per type, hand-built values).
2. Golden files for `ForgeRef` (issue and pull), `ForgeConfig` (every `ForgeKind`), `PullSummary`, `CheckRun`
   (every `CheckState`), `MergeOutcome`, `UsageSummary` (one group, one unpriced model), `HeatmapCell`, `AskRequest`
   (every optional field set and unset): `to_string_pretty` bytes equal the committed file.
3. `ForgeConfig` serialisation contains no key named `token`, `secret` or `password` (checked by walking the JSON
   object keys of a value with all fields set).
4. `ForgeId::deserialize("Bad_ID")`, `""` and 33 characters fail; `"gitea-home"` and 32 `a` characters pass.
5. `ForgeSettings` decodes from JSON without a `forge` key to defaults; `poll_interval_secs: 59` fails `validate`,
   `60` passes; `max_pages: 51` fails.
6. Routes: `routes_are_unique_and_versioned` passes; every new constant starts with `/api/v1/`; a test lists all
   constants above and checks each appears in `ALL`.
7. `cargo check -p dirigent-types --target wasm32-unknown-unknown` and `cargo check -p dirigent-ui` succeed.
8. `[M]` change `Settings.forge` to lack `#[serde(default)]`: test 5 fails. `[M]` make `cost_micros` an `f64`: test 2
   golden comparison fails (the golden file holds integers).

Done when: tests 1-8 pass; `just fmt-check`; clippy and tests for `dirigent-types dirigent-protocol dirigent-ui`.
Model: Sonnet (protocol contract). Wave 0.

## PI1 Forge crate shell, error, token, model (Haiku; S; wave 1; needs PI0)

Creates: `crates/dirigent-forge/Cargo.toml`, `crates/dirigent-forge/src/{lib,error,token,model}.rs`,
`crates/dirigent-forge/tests/token.rs`.
Modifies: `Cargo.toml` (member `crates/dirigent-forge`; `[workspace.dependencies]` line `dirigent-forge` path and version
`0.0.1`; `zeroize` pinned if not already present), `Cargo.lock`.

Behaviour: `Cargo.toml` depends on `dirigent-types`, `reqwest`, `tokio` (features `net`, `time`, `sync`, `rt`, `macros`),
`thiserror`, `tracing`, `zeroize`, `url`. Dev-dependencies `serde_json`, `tokio` (`test-util`).
- `error.rs`: `ForgeError` with `Unauthorized`, `NotFound`, `RateLimited { retry_after_secs: Option<u64> }`, `Forbidden`,
  `Conflict`, `Unexpected { status: u16 }`, `Transport`, `Malformed { field: &'static str }`, `BlockedAddress`,
  `InsecureScheme`, `TooManyPages`. No variant carries a token or a response body.
- `token.rs`: `ForgeToken(Zeroizing<String>)`. `Debug` prints `ForgeToken(***)`. No `Display`, no `Serialize`.
  `ForgeToken::expose(&self) -> &str` is `pub(crate)` only and used by the client's header builder.
  `ForgeToken::hint(&self) -> String` returns the last four characters prefixed by `…` (for the UI), or `…` when the
  token is shorter than eight characters.
- `model.rs`: re-export of the PI0 types plus `Page<T> { items: Vec<T>, truncated: bool }`.
- `lib.rs`: `#![forbid(unsafe_code)]`, `pub enum ForgeKind` re-export, module declarations for `base_url`, `bucket`, `client`, `paging`,
  `github`, `gitlab`, `gitea`, `forgejo` (empty modules with `//!` docs, filled by PI2-PI7), and the `Forge` trait declaration
  with the seven `async fn` signatures of D6 (no impls here). `lib.rs` is owned by PI1 only; later tasks never edit it.

Acceptance tests:

1. `format!("{:?}", ForgeToken::from(\"test-token-0000\"))` equals `ForgeToken(***)`.
2. `ForgeToken` has no `Display` and no `Serialize` impl: compile-fail check is replaced by a test that `serde_json::to_string`
   of a struct holding it does not compile (`trybuild` is not added; the check is the `Cargo.toml` review line in the PR and
   test 4).
3. `hint` of `test-token-0000` is `…0000`; of `abc` is `…`.
4. Tracing capture: a `tracing` subscriber writing into a buffer records `info!(token = ?t)`-style logging of
   `ForgeToken`; the buffer does not contain `test-token-0000`.
5. `ForgeError::RateLimited` `Display` text contains no token and no body (test passes a body string containing
   `test-token-0000` into the constructor path used by `Unexpected`; asserted absent).
6. `cargo clippy -p dirigent-forge --all-targets -- -D warnings` passes; `cargo deny check` passes for the new deps.
7. `[M]` derive `Debug` on `ForgeToken` (remove the manual impl): test 1 and test 4 fail.

Done when: tests pass; gates for `dirigent-forge`. Model: Haiku. Wave 1.

## PI2 Base URL validator, SSRF rules (Haiku; M; wave 2; needs PI1)

Creates: `crates/dirigent-forge/src/base_url.rs`, `crates/dirigent-forge/tests/base_url.rs`.
Modifies: none (`base_url` is declared by PI1).

Behaviour: `pub fn validate(input: &str, policy: &UrlPolicy, resolver: &dyn Resolver) -> Result<Resolved, ForgeError>`.
`Resolver` is a trait `fn resolve(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, std::io::Error>` (synchronous, the
server calls it inside `spawn_blocking`; tests pass a fake). `UrlPolicy { allow_private_hosts: Vec<String>,
allow_insecure_loopback: bool }`. `Resolved { url: Url, addr: SocketAddr }` where `addr` is the first resolved address and
is pinned by the client (PI3).

Rules, in order:
1. Parse with `url::Url`; reject userinfo, query, fragment, and any scheme other than `https`. `http` is accepted only
   when `allow_insecure_loopback` is set and the host is a loopback literal or `localhost`.
2. Host literal or resolved address: every address must be public unless its host string is in `allow_private_hosts`
   (exact match, case-insensitive). Blocked: loopback, unspecified, RFC 1918, 100.64.0.0/10 (CGNAT), 169.254.0.0/16,
   192.0.0.0/24, 192.0.2.0/24, 198.18.0.0/15, 198.51.100.0/24, 203.0.113.0/24, multicast, broadcast; IPv6: `::1`, `::`,
   fc00::/7, fe80::/10, ff00::/8, 2001:db8::/32; IPv4-mapped and IPv4-compatible IPv6 are checked as their IPv4 form.
3. Path: the path prefix is kept (Gitea under a sub-path); a trailing slash is normalised; `..` segments are rejected.
4. Port: any port is allowed; the port is part of `addr`.
5. The function never performs a request.

Acceptance tests:

1. `https://gitea.example.org/` with a resolver returning `203.0.113.7` gives `Ok`, `addr.port() == 443`.
2. Each blocked class from rule 2 (one IPv4 and one IPv6 example per class, 14 cases) with a public host name gives
   `Err(BlockedAddress)`.
3. Hostname resolving to `127.0.0.1` and `169.254.169.254` gives `BlockedAddress`; resolving to one public and one private
   address gives `BlockedAddress` (every address must pass).
4. `allow_private_hosts: [\"gitea.lan\"]` with `gitea.lan` resolving to `10.1.2.3` gives `Ok`; the same host name with a
   different case passes; `gitea.lan.evil.example` does not inherit the allowance.
5. `http://127.0.0.1:3000/` gives `InsecureScheme` unless `allow_insecure_loopback`; with the flag it gives `Ok`. `http://
   gitea.example.org/` gives `InsecureScheme` even with the flag.
6. `https://user:pw@host/`, `https://host/?x=1`, `https://host/#f` each give `Malformed { field: \"url\" }`. `ftp://`,
   `file:///etc` give `InsecureScheme`.
7. `https://host/a/../b` gives `Malformed`; `https://host/gitea/` gives path `/gitea/`.
8. Robustness: 500 seeded random strings (splitmix) and the empty string never panic (`Ok` or `Err`).
9. `[M]` remove the "every address must be public" loop (check only the first address): test 3 fails.

Done when: tests pass; gates for `dirigent-forge`. Model: Haiku (security rule, no concurrency). Wave 2.
