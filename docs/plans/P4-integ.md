# P4 integrations, design: FORGE-01, PLAT-04, USE-01

Features: [FEATURES.md](../FEATURES.md) FORGE-01 (forge integrations), PLAT-04 (CLI), USE-01 (token usage analytics).
Tasks: [P4-integ-tasks-1.md](P4-integ-tasks-1.md) (PI0-PI7, forge), [P4-integ-tasks-2.md](P4-integ-tasks-2.md)
(PI8-PI14, CLI), [P4-integ-tasks-3.md](P4-integ-tasks-3.md) (PI15-PI22, usage, wave table, file ownership).
Constraints: [ARCHITECTURE.md](../ARCHITECTURE.md) sections 2, 4, 6, 7, 9; [AGENTS.md](../../AGENTS.md).
Model: [P2-git.md](P2-git.md) (decisions D1..Dn, task format).

## 1. Findings (file paths from the repo at a067fea)

- `crates/dirigent-server/src/cli/mod.rs` (139 lines) holds the operator subcommands: `healthcheck`, `token rotate`,
  `agents` (module `cli/agents`). It uses `dirigent_store::Store` and `crate::auth`. These need the store, so they stay
  server-side.
- `crates/dirigent-protocol/src/routes.rs` (174 lines) defines route constants as `pub const NAME: &str = "/api/v1/..."`,
  with an `ALL` list checked by `routes_are_unique_and_versioned`. Forge and usage routes follow this style.
- `crates/dirigent-store/src/secrets.rs`: `SecretStore::open(data_dir, env_key)`, `put/get/delete/names(scope, name)`.
  Values are XChaCha20-Poly1305 in `<data_dir>/secrets/values.enc`. `get` returns `Zeroizing<Vec<u8>>`. The store is
  the only place forge tokens may be kept.
- `crates/dirigent-history/src/sources/` has one parser per agent (`claude`, `codex`, `hermes`, `pi_family`, `kiro`,
  `gemini`, `opencode`, ...). `meta.rs` re-exports `dirigent_types::TokenUsage` and `SessionMeta { usage, .. }` (line 110).
  `sources/hermes/db.rs` already reads `input_tokens`, `output_tokens`, `cache_read_tokens`, `cache_write_tokens`.
  Exact field list and per-source coverage are checked in PI15 (not yet read in full).
- `crates/dirigent-history/src/catalog/` holds the SQLite index of sessions. Usage totals are derived from it.
- Workspace `Cargo.toml` already has `reqwest` (0.13.5, `default-features = false`, `cookies`, `json`), `axum` 0.8 (ws),
  `tokio-tungstenite` 0.30.0, `clap` 4 (derive, env), `time` 0.3, `similar`, `tantivy`, `serde_json`, `thiserror`.
  Nothing new for the CLI except what the tasks name.
- The reference `/opt/data/projects/reference/codeg/src-tauri/src/commands/forge.rs` and `personal_agent/forge_acts.rs`
  show the forge command surface. Read only in PI1 (behaviour, not code copy: see the P2 rule on Codeg headers).
- `docs/FEATURES.md` MA-04 (kanban tasks in isolated worktrees, user approves, "never touch the main worktree before
  approval") is the target for "issue or PR becomes a task". PI is not allowed to change MA-04 behaviour.
- No forge, CLI or usage crate exists yet. `dirigent-cli` is planned in ARCHITECTURE section 2 with deps `protocol`.

## 2. Decisions

D1 Where the forge clients live: a new crate `dirigent-forge`, depending on `dirigent-types` and `reqwest` only.
The server depends on it; `dirigent-sched` (MA-04 pickup) gets forge items through the server, not directly.
Rejected: inside `dirigent-server`. The server crate already holds axum, auth and the store, so the forge code could not
be tested without them and the shared suite would need the full server. Rejected: inside `dirigent-drivers`. Drivers
are agent-only and must not gain network clients for forges. A separate crate also makes the SSRF rules reviewable in
one place.

D2 Sync model: polling only, no inbound webhooks. Rejected: webhooks. They need a public unauthenticated endpoint
(against the security rule that every network-exposed endpoint has access control), per-forge HMAC verification
(GitHub `X-Hub-Signature-256`, GitLab `X-Gitlab-Token`, Gitea/Forgejo `X-Gitea-Signature`), and delivery retries. Polling
uses conditional requests (`ETag` / `If-None-Match`, GitLab `Last-Modified`), a default interval of 5 minutes and a floor
of 60 seconds, and a per-forge request budget. Webhooks stay a follow-up (open question Q2).

D3 Token storage: `SecretStore` scope `forge:<forge-id>`, name `token`. The browser gets only a boolean `has_token` and
a masked hint, never the value (ARCHITECTURE section 6). `ForgeToken` wraps `Zeroizing<String>` with a `Debug` impl
that prints `ForgeToken(***)`. No `Display`. Tracing spans carry the forge id, never the token or an `Authorization`
header. Test `PI3[M]` breaks the redaction.

D4 SSRF-safe base URLs for self-hosted instances. Rules, enforced in `dirigent-forge::base_url`:
- scheme `https` only; `http` allowed only for loopback hosts when the operator sets `allow_insecure_loopback = true`;
- the host is resolved once before the request (`tokio::net::lookup_host` in `spawn_blocking` or the async resolver);
  every resolved address must be public, unless the forge is in the operator's explicit `allow_private_hosts` list;
  rejected classes: loopback, RFC 1918 and 4193 private, link-local (169.254.0.0/16, fe80::/10), unspecified, multicast,
  documentation ranges, IPv4-mapped IPv6 of any of these;
- the client pins the checked address with `ClientBuilder::resolve` (anti DNS rebinding) and sets
  `redirect(Policy::none())`;
- no userinfo in the URL, no query, no fragment; port allowed; path prefix allowed (Gitea behind a sub-path);
- the API path is built from an enum of endpoints, never from user input.
Rejected: a plain host allowlist. It stops arbitrary hosts but not a self-hosted host that resolves to 127.0.0.1 or
to the cloud metadata address.

D5 Rate limits and pagination. Each forge client holds a token bucket (default 5 requests/second, burst 10) plus a
`Retry-After` / `X-RateLimit-Reset` honouring backoff. Pagination: GitHub and Gitea/Forgejo use `page` + `per_page`
(max 100), GitLab uses `page` + `per_page` (max 100) with `X-Next-Page`. A list call stops at `max_pages` (default 10,
cap 50) and returns `truncated: true`.

D6 Common interface: an async trait `Forge` with `list_issues`, `list_pulls`, `get_issue`, `get_pull`, `list_checks`,
`merge_pull`, `create_comment` (writes only through the explicit user action). Merge is always user-initiated; no
automatic merge. The four adapters (`github`, `gitlab`, `gitea`, `forgejo`) differ only in URL shape and JSON mapping.
Gitea and Forgejo share one mapper (Forgejo is a Gitea fork with the same v1 API); Forgejo has its own module so later
divergence is local. Rejected: one generic adapter with config flags. Field names differ enough (`pull_request` vs
`merge_request`, `state` values, check-run shapes) that a flag matrix would be harder to test than four mappers.

D7 MA-04 bridge: an issue or PR becomes a task by an explicit user action or by an opt-in auto-pickup rule. The task
stores `source = { forge, kind, number, url }` and the MA-04 flow (isolated worktree, approval) is unchanged. Pickup
never checks out a branch from a forge PR into the main worktree.

D8 PLAT-04 CLI shape. Two binaries are not allowed to share one name. The client binary is `dirigent`, built from the
new crate `dirigent-cli` (depends on `dirigent-protocol`, `clap`, `tokio`, `tokio-tungstenite`, `serde_json`). Operator
commands (`healthcheck`, `token rotate`, `agents`) stay in `dirigent-server`'s own binary, because they need the store
and cannot be linked into the client (layering). Rejected: moving them into `dirigent-cli` with a dependency on the
server crate (breaks the one-way graph). Q1 asks whether the operator commands should keep their name on the server
binary.

D9 CLI transport: HTTPS JSON commands through `dirigent-protocol` routes, plus the WebSocket event stream for streaming.
`dirigent ask -a <agent> "<prompt>"` reads stdin when no prompt is given and the prompt is `-`; it prints text to
stdout, progress to stderr, and exits with a stable code: 0 completed, 1 agent error, 2 usage error, 3 server
unreachable, 4 permission request that the CLI cannot answer (`--auto-deny` default). `--json` prints one NDJSON event
per line (the event schema of `dirigent-protocol::ws`). `dirigent attach <session>` replays from the sequence cursor
the same way the browser does (ARCHITECTURE 3.1).

D10 CLI auth: the token comes from `DIRIGENT_TOKEN` or `--token-file`, never from a command-line argument (it would
show in `ps`). The CLI never prints it. The pairing flow is not reimplemented: the CLI requires a token already
created by `dirigent-server token rotate` or the browser pairing.

D11 USE-01 data source: the agents' own records. `dirigent-history` parsers read `TokenUsage` per session and per
turn; Dirigent keeps an aggregated `usage_daily` table (SQLite, ARCHITECTURE section 4) keyed by
`(day, project, agent, model, session)`. Totals must equal the agent's record on fixtures (FEATURES done-when).
Rejected: summing from Dirigent's own transcripts for driven sessions only (it would miss every session started in
the agent's own CLI).

D12 Prices: a versioned data file `data/prices/list-prices-2026-12-05.toml` (the date is in the name and in the
`as_of` field). Read at startup, never fetched at runtime. Refresh only by a user opt-in command that the user runs
(`dirigent prices update`, out of scope for PI, see Q3). Cost is computed per model with cache read and cache write
rates where the provider publishes them, and shown as "list price, not your bill". Rejected: an online price API (a
runtime network call that sends nothing sensitive but still changes results silently).

D13 USE-01 UI: heatmap (days x weeks, from `usage_daily`), trend lines, cache hit rate
(`cache_read / (input + cache_read)`), and breakdown tables by project, agent, model and session. Virtualised session
table (ARCHITECTURE section 5). New UI files only under `crates/dirigent-ui/src/usage/`.

## 3. Crate and module layout

| Crate | New or changed | Size | Licence | In Cargo.toml |
|---|---|---|---|---|
| `dirigent-forge` | new | M | MIT/Apache-2.0 (own code) | new member |
| `dirigent-cli` | new (binary `dirigent`) | M | MIT/Apache-2.0 | new member |
| `dirigent-history` | adds `usage` export | S | own | yes |
| `dirigent-store` | adds migration for `usage_daily`, `forge_accounts`, `task.source` | S | own | yes |

Forge crate, files:
- `crates/dirigent-forge/src/lib.rs`: re-exports, `Forge` trait, `ForgeKind { GitHub, GitLab, Gitea, Forgejo }`.
- `src/error.rs`: `ForgeError` (thiserror). Variants: `Unauthorized`, `NotFound`, `RateLimited { retry_after }`,
  `Forbidden`, `Conflict`, `Unexpected { status }`, `Transport`, `Malformed { field }`, `BlockedAddress`,
  `InsecureScheme`. Never contains the token or a response body.
- `src/base_url.rs`: `ValidatedBaseUrl`, `validate(input, policy) -> Result<Resolved, ForgeError>`, `Resolved { url, addr }`.
- `src/client.rs`: `ForgeClient::new(cfg: ForgeConfig, token: Option<ForgeToken>)`, bucket, retry, pagination driver.
- `src/token.rs`: `ForgeToken` (D3).
- `src/github/{mod,map}.rs`, `src/gitlab/{mod,map}.rs`, `src/gitea/{mod,map}.rs`, `src/forgejo/{mod,map}.rs`.
- `src/model.rs`: `Issue`, `PullRequest`, `CheckRun`, `MergeOutcome`, `ForgeRef` (shared with `dirigent-types`, see below).
- `tests/suite.rs`: the one shared integration suite, run four times (`suite::run::<GitHub>` etc.).
- `tests/fixtures/{github,gitlab,gitea,forgejo}/*.json`: synthetic JSON only, hand-written from the public API shapes.

Shared types (`dirigent-types`, PI0 only): `ForgeKind`, `ForgeRef`, `IssueSummary`, `PullSummary`, `CheckState`,
`ForgeSettings { forges: Vec<ForgeConfig>, poll_interval_secs }`. Contract additions for the protocol go to PI0 only.

Server additions (not a new crate): `crates/dirigent-server/src/forge/{mod,poll,routes,pickup}.rs`. The server owns
polling tasks, the token secret scope and the bridge to MA-04.

Protocol: `crates/dirigent-protocol/src/routes.rs` gets `FORGE_*` and `USAGE_*` constants (listed in PI0, PI15).
`crates/dirigent-protocol/src/api/{forge,usage}.rs` for bodies.

CLI crate:
- `crates/dirigent-cli/src/main.rs`: clap tree, exit codes (D9).
- `src/config.rs`: server URL, token file, env (`DIRIGENT_URL`, `DIRIGENT_TOKEN`).
- `src/ask.rs`, `src/attach.rs`, `src/output.rs` (text and NDJSON), `src/client.rs` (HTTPS + WebSocket).

## 4. Routes (style of `routes.rs`)

Forge (PI0): `FORGE_LIST` `/api/v1/forge/list`, `FORGE_ADD` `/api/v1/forge/add`, `FORGE_REMOVE` `/api/v1/forge/remove`,
`FORGE_TOKEN_SET` `/api/v1/forge/token/set` (write-only body, response `has_token`), `FORGE_ISSUES` `/api/v1/forge/issues/list`,
`FORGE_PULLS` `/api/v1/forge/pulls/list`, `FORGE_CHECKS` `/api/v1/forge/checks/list`, `FORGE_MERGE` `/api/v1/forge/pulls/merge`,
`FORGE_TO_TASK` `/api/v1/forge/to-task`.

Usage (PI15): `USAGE_SUMMARY` `/api/v1/usage/summary` (totals, cache hit rate, cost), `USAGE_HEATMAP`
`/api/v1/usage/heatmap`, `USAGE_BREAKDOWN` `/api/v1/usage/breakdown` (`by` = project | agent | model | session).

Every body is a typed struct in `dirigent-protocol::api`. Mutating routes need CSRF (ARCHITECTURE section 6). All
forge and usage routes require an authenticated session; an unauthenticated request gets `401` with no data
(FEATURES PLAT-02).
