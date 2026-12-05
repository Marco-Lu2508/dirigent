# P4 integrations, tasks part 3: forge server, polling, UI, MA-04 bridge

Design: [P4-integ.md](P4-integ.md) (D2 polling, D3 token, D7 bridge, section 3 server additions, section 4 routes).
Rules: [tasks-1](P4-integ-tasks-1.md) "Rules for every task". Previous: [tasks-2](P4-integ-tasks-2.md) (PI3-PI9).
Next: [tasks-4](P4-integ-tasks-4.md) (PI15-PI20, CLI). Tasks here: PI10-PI14.

## PI10 Store: forge accounts, task source (Haiku; S; wave 5; needs PI0)

Verified in `crates/dirigent-store/src/secrets.rs` (a067fea): `SecretStore::{open, put, get, delete, names}` take
`scope: &str, name: &str`; `get` returns `Zeroizing<Vec<u8>>`. Migration directory and the task row type are not yet read:
`verify in PI10` for the migration file naming and the `Task` struct location (`grep -rn "struct Task" crates/dirigent-store`).

Creates: `crates/dirigent-store/migrations/<next>_forge_usage.sql` (name verified in PI10), `crates/dirigent-store/src/forge_accounts.rs`,
`crates/dirigent-store/tests/forge_accounts.rs`.
Modifies: `crates/dirigent-store/src/lib.rs` (module declaration), the `Task` row type (adds `source: Option<String>` holding
JSON `ForgeSource { forge, kind, number, url }`; nullable, so existing rows stay valid).

Behaviour:
- Table `forge_accounts(id TEXT PRIMARY KEY, kind TEXT NOT NULL, base_url TEXT NOT NULL, allow_private_hosts TEXT NOT NULL,
  allow_insecure_loopback INTEGER NOT NULL, max_pages INTEGER NOT NULL, created_at_ms INTEGER NOT NULL)`. No token column (D3).
- `usage_daily` is NOT created here; it belongs to PI21 (its own migration, same file series).
- `ForgeAccounts::{list, insert, remove}` with parameterised queries only.
- Token value lives only in `SecretStore` (scope `forge:<id>`, name `token`); `has_token` is derived from `names(scope)`.

Acceptance tests:

1. Migration applies to an empty DB and to a DB at the previous migration (both via the store's existing test helper).
2. `insert` then `list` returns the account with equal fields; `remove` deletes it and its secret (`SecretStore::delete`).
3. `Task` rows written before the migration decode with `source == None`.
4. A `forge_accounts` row contains no column whose name matches `token`, `secret` or `password` (checked via `PRAGMA table_info`).
5. `[M]` store the token in the `forge_accounts` row: test 4 fails.

Done when: tests pass; gates for `dirigent-store`. Model: Haiku. Wave 5.

## PI11 Server forge module: routes, token set, redaction (Sonnet; M; wave 5; needs PI3, PI10)

Why Sonnet: the route layer carries the token boundary and CSRF on writes (protocol and auth). Sonnet by the model rule for
protocol cores.

Creates: `crates/dirigent-server/src/forge/mod.rs`, `crates/dirigent-server/src/forge/routes.rs`,
`crates/dirigent-server/src/forge/state.rs` (registry of `ForgeClient`s per forge id, `Arc<Mutex<...>>`),
`crates/dirigent-server/tests/forge_routes.rs`, `crates/dirigent-server/tests/forge_auth.rs`.
Modifies: `crates/dirigent-server/src/lib.rs` (mounts the router; no other change), `crates/dirigent-server/src/main.rs`
only if the router must be merged there (verify in PI11 with `grep -n "Router" crates/dirigent-server/src/*.rs`).

Behaviour:
- Handlers for the eleven `FORGE_*` routes of PI0 (`FORGE_LIST`, `FORGE_ADD`, `FORGE_REMOVE`, `FORGE_TOKEN_SET`,
  `FORGE_ISSUES`, `FORGE_PULLS`, `FORGE_CHECKS`, `FORGE_MERGE`, `FORGE_TO_TASK`). `FORGE_TO_TASK` is implemented in PI14;
  PI11 returns `501` for it, asserted in test 4.
- `FORGE_ADD`: validates the base URL with `dirigent_forge::base_url::validate` inside `tokio::task::spawn_blocking` using
  the system resolver (`std::net::ToSocketAddrs`), then stores the account. The validator's `Resolved` is kept for the client.
- `FORGE_TOKEN_SET`: body `{ token }` is written to `SecretStore` (scope `forge:<id>`, name `token`) and the response is
  `{ has_token: true, hint }` (`ForgeToken::hint`). The token is never echoed, never logged, and the request body is not
  included in tracing (the handler is `#[instrument(skip(body))]`).
- Read routes (`LIST`, `ISSUES`, `PULLS`, `CHECKS`) return typed bodies from `dirigent-protocol::api::forge`; a `ForgeError`
  maps to HTTP status (`Unauthorized` to 401 with no body, `NotFound` 404, `RateLimited` 429 with `Retry-After`, `BlockedAddress`
  and `InsecureScheme` 422, others 502).
- `FORGE_MERGE` is a mutating route: CSRF check (ARCHITECTURE section 6) and an explicit body field `confirm: true` else `400`.
- All forge routes require an authenticated session; an unauthenticated request gets `401` before any handler runs.

Acceptance tests:

1. `FORGE_ADD` with `https://127.0.0.1/` gives `422` with `BlockedAddress`; with `https://gitea.example.org/` and a fake
   resolver (test seam via a `Resolver` field in `ForgeState`) gives `200`.
2. `FORGE_TOKEN_SET` with `test-token-0000` returns `{ has_token: true, hint: "…0000" }`; the response body, the tracing
   capture and the `forge_accounts` row do not contain `test-token-0000`.
3. `FORGE_LIST` returns `has_token` and no key named `token` (walk the JSON keys).
4. Every route without a session returns `401` with an empty body; `FORGE_TO_TASK` returns `501`.
5. `FORGE_MERGE` without the CSRF header returns `403`; with `confirm` missing returns `400`; with both returns the merge outcome
   from the stub.
6. `[M]` return `ForgeError::Unauthorized`'s body in the 401 response: test 4 fails (body must be empty).

Done when: tests pass; gates for `dirigent-server`. Model: Sonnet. Wave 5.

## PI12 Polling with conditional requests and budget (Sonnet; M; wave 6; needs PI11)

Why Sonnet: a concurrency core (one polling task per forge, shared state, cancellation on remove).

Creates: `crates/dirigent-server/src/forge/poll.rs`, `crates/dirigent-server/tests/forge_poll.rs`.
Modifies: `crates/dirigent-server/src/forge/mod.rs` (spawns and cancels poll tasks on add and remove), `crates/dirigent-server/src/forge/state.rs`.

Behaviour (D2):
- One task per forge account. Interval from `ForgeSettings.poll_interval_secs` (default 300, floor 60 from PI0 validation).
- Conditional requests: stores the `ETag` per endpoint and sends `If-None-Match`; GitLab uses `Last-Modified` and `If-Modified-Since`.
  A `304` is not counted as a change and does not parse a body.
- Budget: the per-forge bucket of PI3 is shared with user requests; poll requests take the bucket with a lower priority
  (user requests first; a poll that waits more than the interval is skipped and logged as `skipped: budget`).
- On `RateLimited { retry_after_secs }` the poll sleeps for that duration; it never retries inside the same tick.
- Cancellation: removing a forge aborts its task (`JoinHandle::abort`) and drops its client; no request after removal.
- Each cycle emits `GlobalEvent::Forge(ForgeEvent::Updated { forge })` on the existing event bus when data changed.

Acceptance tests (paused tokio clock):

1. Interval 60 s: over 180 simulated seconds the stub sees three requests per endpoint.
2. Second poll returns `304` with the stored `ETag`: the stub sees `If-None-Match`; no `Updated` event is emitted.
3. A `429` with `Retry-After: 120` pauses the forge poll for 120 s; no request during the pause.
4. Remove during a poll: after the removal event, the stub sees zero further requests (asserted over 300 s).
5. The budget: user request and poll compete for one bucket; the user request completes within one bucket tick.
6. `[M]` remove the `If-None-Match` header: test 2 fails.
7. `[M]` set the floor to 10 s: test 1 fails (more requests than three).

Done when: tests pass; gates for `dirigent-server`. Model: Sonnet. Wave 6.

## PI13 UI forge pane (Haiku; L; wave 7; needs PI11, PI12, PI0 `apply_global` arm)

Creates: `crates/dirigent-ui/src/forge/mod.rs`, `crates/dirigent-ui/src/forge/accounts.rs` (add, remove, token set form),
`crates/dirigent-ui/src/forge/lists.rs` (issues, pulls, checks tables), `crates/dirigent-ui/src/forge/merge.rs`
(merge dialog with method choice and confirm), `crates/dirigent-ui/src/forge/to_task.rs` (button and source chip),
`crates/dirigent-ui/src/forge/tests.rs`, `crates/dirigent-ui/tests/forge_ui.rs`.
Modifies: `crates/dirigent-ui/src/state.rs` (replaces the PI0 no-op arm with `GlobalEvent::Forge(e) => forge::apply(state, e)`;
the `Usage` arm stays until PI25), `crates/dirigent-ui/src/lib.rs` (adds `mod forge;`), the settings page module
(verify the file in PI13 with `grep -rn "settings" crates/dirigent-ui/src --include=*.rs -l`).

Behaviour:
- Forge pane in settings: list of accounts, add form (kind, base URL, private host allowlist, insecure loopback toggle), token
  field (write-only input, cleared after submit, shows only `hint` and `has_token`).
- Lists: issues and pulls with state filter; checks shown under each pull; "Create task" button on any row (calls `FORGE_TO_TASK`
  in PI14; disabled until PI14 ships).
- Merge: a dialog with method (`Merge`, `Squash`, `Rebase`), a confirm checkbox, and the title of the pull; merge is never
  triggered by one click.
- Virtualised list for more than 200 rows (ARCHITECTURE section 5).
- No new JavaScript or npm; plain Leptos components (ARCHITECTURE section 5).

Acceptance tests:

1. The token input clears after submit; the DOM text does not contain the token after a successful set (WASM test or
   `dirigent-ui` unit test over the state struct, whichever compiles).
2. A merge click without the confirm checkbox does not send `FORGE_MERGE`.
3. Lists show 500 synthetic rows without rendering more than the viewport plus overscan (count rendered rows in the test).
4. `cargo check -p dirigent-ui` and `cargo check -p dirigent-ui --target wasm32-unknown-unknown` pass.
5. `[M]` send `FORGE_MERGE` on the first click: test 2 fails.

Done when: tests pass; gates for `dirigent-ui`; the `dirigent-bench` UI budget (ARCHITECTURE section 7) is re-run and recorded.
Model: Haiku. Wave 7.

## PI14 MA-04 bridge: forge item to task, opt-in auto-pickup (Sonnet; M; wave 8; needs PI10, PI11, PI12)

Why Sonnet: it touches the MA-04 task lifecycle, which is a concurrency and approval boundary.

Creates: `crates/dirigent-server/src/forge/pickup.rs`, `crates/dirigent-server/tests/forge_pickup.rs`.
Modifies: `crates/dirigent-server/src/forge/routes.rs` (implements `FORGE_TO_TASK`; replaces the PI11 `501`),
`crates/dirigent-server/src/forge/poll.rs` (calls the auto-pickup hook after a change), `crates/dirigent-store` task creation
path only through the `source` field of PI10 (the function name is `verify in PI14` with `grep -rn "fn create_task" crates/`).

Behaviour (D7):
- `FORGE_TO_TASK` body `{ forge, kind, number }`: the server fetches the item (`get_issue` or `get_pull`), creates an MA-04 task
  with `source = ForgeSource { forge, kind, number, url }`, and returns the task id. The task then follows the MA-04 flow
  unchanged: isolated worktree and approval.
- Auto-pickup: off by default; an opt-in rule per forge `{ label, enabled }` on issues only. A matching issue creates a task
  once; a dedupe key `(forge, kind, number)` prevents repeats across polls.
- A forge PR is never checked out into the main worktree: pickup creates the task only; the PR head branch is fetched into the
  task's isolated worktree, and the main worktree is never touched (asserted by test 4).
- Pickup never calls `merge_pull` or `create_comment` (PI9 guard).

Acceptance tests:

1. `FORGE_TO_TASK` for issue 7 creates one task with `source.number == 7` and `source.url` equal to the stub's `html_url`.
2. Auto-pickup off (default): a poll that sees a labelled issue creates zero tasks.
3. Auto-pickup on: the same issue seen across three polls creates exactly one task (dedupe).
4. A pull picked up: the main worktree's `git status` and `HEAD` are unchanged (fixture repo in a temp dir); the task worktree
   has the PR head ref.
5. Pickup code has no call to `merge_pull` (a grep test over `pickup.rs` fails if it finds `merge_pull` or `create_comment`).
6. `[M]` check out the PR branch in the main worktree: test 4 fails.

Done when: tests pass; gates for `dirigent-server`. Model: Sonnet. Wave 8.

## Part 3 notes

- PI12 uses the bucket from PI3 unchanged; if PI3's bucket API differs at build time, the builder stops and reports.
- The `apply_global` arm in PI13 must not drop the PI0 no-op for `Usage` (it is removed in PI25, not here).
