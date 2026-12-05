# P4 integrations, tasks part 5: usage analytics (USE-01), wave table, file ownership, open questions

Design: [P4-integ.md](P4-integ.md) (D11 data source, D12 prices, D13 UI, section 4 routes).
Rules: [tasks-1](P4-integ-tasks-1.md) "Rules for every task". Previous: [tasks-4](P4-integ-tasks-4.md) (PI15-PI20, CLI).
FEATURES USE-01 done-when: "Totals match the agents' own usage records on fixtures".

Verified at a067fea: `TokenUsage { input_tokens, output_tokens, cache_read_tokens, cache_write_tokens }` with `total()` and
`add()` in `crates/dirigent-types/src/context.rs`. `dirigent-history` exists with parsers under `src/sources/`. The
`usage_daily` table does not exist (PI21 creates it; ARCHITECTURE section 4 names usage as a SQLite app-state table).
`crates/dirigent-store/src/sqlite.rs` does not exist: the store's SQLite layer is verified in PI21 with
`grep -rn "Connection::open\|migrate" crates/dirigent-store/src`.

## PI21 Usage store: daily aggregate table and migration (Haiku; M; wave 2; needs PI0)

Creates: `crates/dirigent-store/migrations/0005_usage.sql` (`0004` is PI10's `forge_accounts` migration), `crates/dirigent-store/src/usage.rs`, `crates/dirigent-store/tests/usage.rs`.
Modifies: `crates/dirigent-store/src/lib.rs` (module declaration).

Behaviour:
- Table `usage_daily(day TEXT NOT NULL, project TEXT NOT NULL, agent TEXT NOT NULL, model TEXT NOT NULL, session TEXT NOT NULL,
  input INTEGER NOT NULL, output INTEGER NOT NULL, cache_read INTEGER NOT NULL, cache_write INTEGER NOT NULL,
  sessions_turns INTEGER NOT NULL, PRIMARY KEY (day, project, agent, model, session))`. Day is `YYYY-MM-DD` in the local
  timezone of the record's timestamp (D11 names the key; the timezone rule is an open question Q4).
- `usage::upsert_day(tx, rows: &[UsageRow])` replaces the row for each key (idempotent re-import, no double counting).
- `usage::query_summary(conn, UsageQuery) -> UsageSummary-rows`, `query_heatmap`, `query_breakdown(group)`; all parameterised.
- All numbers are integers; no floats in the table.

Acceptance tests:

1. Migration applies to an empty DB and to a DB at `0003`.
2. `upsert_day` twice with the same key leaves one row with the second values (no double counting).
3. Two sessions on the same day with the same agent and model sum in `query_summary` totals.
4. Heatmap for 7 days returns 7 `HeatmapCell` values in day order, zeros included.
5. `[M]` make the upsert an `INSERT` without the conflict clause: test 2 fails.

Done when: tests pass; gates for `dirigent-store`. Model: Haiku. Wave 2.

## PI22 Price table: versioned data file, cost at list prices (Haiku; M; wave 3; needs PI0)

Creates: `data/prices/list-prices-2026-12-05.toml` (`as_of = "2026-12-05"`; one table per model; per-model fields
`input_per_mtok_micros`, `output_per_mtok_micros`, `cache_read_per_mtok_micros`, `cache_write_per_mtok_micros`; a model with no
published cache rate uses the input rate and is flagged `cache_rate_assumed = true`). Each rate is filled from the provider's
public price page at the time of the build with the source URL in a comment; a rate the builder cannot verify is left out and the
model is listed in `unpriced_models` at runtime (never guessed).
`crates/dirigent-store/src/prices.rs` or `crates/dirigent-history/src/prices.rs` (decided by PI22: the history crate owns
the TokenUsage parsing, so the price loader goes next to `usage` export; the decision is recorded in the PR), `tests/prices.rs`.
Modifies: the crate's `lib.rs` (module declaration), `Cargo.toml` only if `toml` is not yet a workspace key (`verify in PI22`
with `grep -n "^toml" Cargo.toml`; if missing, the workspace key line is added in this task and nowhere else).

Behaviour:
- `prices::load(path) -> Result<PriceTable, PriceError>` reads the file at startup. It is never fetched at runtime (D12).
- `cost_micros(usage: &TokenUsage, rates: &ModelRates) -> i64` integer arithmetic only; rounds half up.
- The UI label is "list price, not your bill" (D12).

Acceptance tests:

1. `load` reads the committed file and `as_of == "2026-12-05"`.
2. `cost_micros` of `input = 1_000_000` at 3_000_000 micro-dollars per MTok equals `3_000_000`.
3. A model absent from the table appears in `unpriced_models` and its cost is `None`, never zero.
4. Cache read and write rates are applied separately; the assumed-rate flag is set when the table says so.
5. The loader does not open a network socket (test with the network disabled in the test runner: a test that runs `load` in a
   process where `TcpStream::connect` is intercepted is not possible in std, so the check is a grep test: `prices.rs` contains
   no `reqwest`, `TcpStream` or `http`).
6. `[M]` use floats for the cost: test 2 fails on a value rounded differently for a non-round input (`1_234_567` tokens).

Done when: tests pass; gates for the crate that owns the loader. Model: Haiku. Wave 3.

## PI23 Parsers: TokenUsage per session and turn, aggregation to usage_daily (Sonnet; L; wave 4; needs PI21, PI22)

Why Sonnet: the aggregation is the totals contract of FEATURES USE-01 and reads every agent's record format; wrong totals are
silent.

Creates: `crates/dirigent-history/src/usage.rs` (export: `usage_rows(session_records) -> Vec<UsageRow>`),
`crates/dirigent-history/tests/usage_fixtures.rs`, `crates/dirigent-history/tests/fixtures/usage/{claude,codex,gemini,hermes}/*.jsonl`
(synthetic records written by hand, one file per agent family present in `src/sources/`; the list is verified in PI23 with
`ls crates/dirigent-history/src/sources`). The usage events in the Dirigent transcript (driven sessions) are read from the
transcript store (`verify in PI23`).
Modifies: `crates/dirigent-history/src/lib.rs` (`pub mod usage;`), the source modules only if a per-turn usage field is not
yet exposed (`verify in PI23`: `grep -rn "TokenUsage" crates/dirigent-history/src`).
Store writes go through PI21 functions only; this task does not edit `crates/dirigent-store`.

Behaviour:
- Per session, per turn: `TokenUsage` from the agent's own record. A turn without a usage record is counted as zero tokens and
  listed in `missing_usage_turns` (never estimated).
- Driven sessions (started in Dirigent): the transcript's usage events are read as the source of truth; if an agent record
  exists for the same turn, the two must agree or the difference is reported, not summed.
- Sessions started in the agent's own CLI: the agent record is the only source (D11).
- Day key from the record timestamp converted to the local timezone (Q4).

Acceptance tests:

1. On each synthetic fixture, the sum of `usage_rows` equals the hand-computed totals stored next to the fixture
   (`expected.json`): input, output, cache_read, cache_write per agent family.
2. A driven session whose transcript and agent record disagree by one token reports the difference and does not double count.
3. A turn with no usage record appears in `missing_usage_turns`; its tokens are zero.
4. Two sessions in the same day, same agent and model: one `usage_daily` row per key with the summed values (via PI21).
5. Re-running the import on the same fixture leaves totals unchanged (idempotence through PI21 test 2).
6. `[M]` drop the cache_write field in the aggregation: test 1 fails.

Done when: tests 1-6 pass; gates for `dirigent-history`. Model: Sonnet (totals contract). Wave 4.

## PI24 Usage query routes and typed bodies (Sonnet; M; wave 5; needs PI21, PI23)

Why Sonnet: the route layer is a protocol boundary and enforces the auth rule of section 4 for every usage route.

Creates: `crates/dirigent-server/src/usage/mod.rs`, `crates/dirigent-server/src/usage/routes.rs`, `crates/dirigent-server/tests/usage_routes.rs`.
Modifies: `crates/dirigent-server/src/lib.rs` (mounts the usage router; no other change), `crates/dirigent-protocol/src/api/usage.rs`
only if a field from PI0 is missing (in that case the builder stops and reports: this task does not edit the PI0 contract).

Behaviour:
- `USAGE_SUMMARY`, `USAGE_HEATMAP`, `USAGE_BREAKDOWN` (`by` = project | agent | model | session, from `UsageGroup`).
- Date range: `from_day` and `to_day` required, max 366 days, `from_day <= to_day`; else `400`.
- Every route requires an authenticated session (`401` with no body) and is read-only.
- The response includes `price_list_as_of` (PI22) and `unpriced_models`.

Acceptance tests:

1. Unauthenticated request to each of the three routes gives `401` with an empty body.
2. A range of 367 days gives `400`.
3. `USAGE_BREAKDOWN` `by=agent` sums to the same totals as `USAGE_SUMMARY` for the same range (checked with the fixture from PI23).
4. The summary includes `cache_hit_rate_permille` equal to `cache_read * 1000 / (input + cache_read)` (integer division).
5. `[M]` return the response without the auth check: test 1 fails.

Done when: tests pass; gates for `dirigent-server`. Model: Sonnet. Wave 5.

## PI25 Usage UI: heatmap, trends, cache hit rate, breakdown tables (Haiku; L; wave 7; needs PI24, PI13 for the `apply_global` arm)

Creates: `crates/dirigent-ui/src/usage/mod.rs`, `crates/dirigent-ui/src/usage/heatmap.rs`, `crates/dirigent-ui/src/usage/trend.rs`,
`crates/dirigent-ui/src/usage/breakdown.rs`, `crates/dirigent-ui/src/usage/table.rs` (virtualised session table, ARCHITECTURE
section 5), `crates/dirigent-ui/tests/usage_ui.rs`.
Modifies: `crates/dirigent-ui/src/state.rs` (replaces the PI0 `Usage` no-op arm with `GlobalEvent::Usage(e) => usage::apply(state, e)`;
the arm is the only change in this file), `crates/dirigent-ui/src/lib.rs` (adds `mod usage;`), the navigation module (verify the
file with `grep -rn "Nav\|nav" crates/dirigent-ui/src --include=*.rs -l`).

Behaviour (D13): heatmap days x weeks from `USAGE_HEATMAP`; trend lines from `USAGE_SUMMARY` groups over days; cache hit rate
from `cache_hit_rate_permille`; breakdown tables by project, agent, model, session; each cost cell shows the label "list price,
not your bill" once per view. Unpriced models are listed with a note, never with a zero cost.

Acceptance tests:

1. Heatmap for 366 days renders 366 cells (count in the view model, not DOM).
2. A model in `unpriced_models` shows "not priced" text and no currency value.
3. Session table with 2,000 rows renders no more than the viewport plus overscan.
4. `cargo check -p dirigent-ui` and the wasm32 check pass.
5. `[M]` show a cost for an unpriced model as `$0`: test 2 fails.

Done when: tests pass; gates for `dirigent-ui`; `dirigent-bench` UI budget re-run and recorded. Model: Haiku. Wave 7.

## Wave table

Waves are dependency levels with file conflicts resolved: a task runs after every task it needs, and two tasks in one
wave never own the same file. Each task's header carries the same wave number.

| Wave | Tasks | Why this wave |
|---|---|---|
| 0 | PI0 | shared contract, first |
| 1 | PI1, PI10 | forge crate shell (owns `forge/lib.rs`, root `Cargo.toml` member); store `forge_accounts` (owns store `lib.rs`, migration 0004) |
| 2 | PI2, PI15, PI21 | URL validator; CLI shell (root `Cargo.toml` member, after PI1); usage store (store `lib.rs`, after PI10) |
| 3 | PI3, PI16, PI22 | client core (Sonnet); `ask` (needs PI15); price table (root `Cargo.toml` key only if missing, after PI15) |
| 4 | PI4, PI5, PI6, PI11, PI18, PI20, PI23 | GitHub, GitLab, Gitea adapters; server forge routes (PI3, PI10); `attach` (PI16); layering test; usage aggregation (PI21, PI22) |
| 5 | PI7, PI12, PI17, PI19, PI24 | Forgejo (PI6); polling (PI11); e2e smoke (PI11, PI16); CLI docs (PI16, PI18); usage routes (PI21, PI23) |
| 6 | PI8, PI9, PI13, PI14 | shared suite (all four adapters); write actions (adapter `mod.rs` files from PI4-PI7); forge UI; MA-04 bridge |
| 7 | PI25 | usage UI (PI24, PI13; `ui/state.rs` and `ui/lib.rs` after PI13) |

Wave count: 26 tasks (PI0-PI25), 8 waves (0-7). Critical path: PI0 (W0) - PI1 (W1) - PI2 (W2) - PI3 (W3) - PI4 (W4) - PI7 (W5) - PI8 (W6). The longest usage chain is PI21 (W2) - PI23 (W4) - PI24 (W5) - PI25 (W7), with PI25 also waiting on PI13 (W6).

## File ownership

| File | Owner (wave) | Later edits |
|---|---|---|
| `Cargo.toml` (workspace root) | PI1 (W1, forge member and key), PI15 (W2, CLI member) | PI22 (W3, only if `toml` key is missing) |
| `Cargo.lock` | every task that changes deps | regenerated by the parent after each wave merge, not an owner conflict |
| `crates/dirigent-types/src/{forge,usage,cli,lib,settings,settings_patch}.rs` | PI0 (W0) | none |
| `crates/dirigent-protocol/src/{api,routes}.rs` | PI0 (W0) | none (PI24 stops rather than edit) |
| `crates/dirigent-forge/src/lib.rs` | PI1 (W1) only | none (adapters and client live in their own modules) |
| `crates/dirigent-forge/Cargo.toml` | PI1 (W1) | PI3 (W3, TLS feature if needed) |
| `crates/dirigent-store/src/lib.rs` | PI10 (W1) | PI21 (W2) |
| `crates/dirigent-server/src/lib.rs` | PI11 (W4) | PI24 (W5, mounts usage router) |
| `crates/dirigent-server/src/forge/{mod,state}.rs` | PI11 (W4) | PI12 (W5) |
| `crates/dirigent-server/src/forge/routes.rs` | PI11 (W4, `FORGE_TO_TASK` returns 501) | PI14 (W6) |
| `crates/dirigent-server/src/forge/poll.rs` | PI12 (W5) | PI14 (W6, auto-pickup hook) |
| `crates/dirigent-forge/src/{github,gitlab,gitea,forgejo}/mod.rs` | PI4, PI5, PI6 (W4), PI7 (W5) | PI9 (W6, write methods) |
| `crates/dirigent-cli/src/main.rs` | PI15 (W2) | PI16 (W3), PI18 (W4) |
| `crates/dirigent-cli/src/client.rs` | PI16 (W3) | PI18 (W4) |
| `crates/dirigent-cli/Cargo.toml` | PI15 (W2) | PI16 (W3) |
| `crates/dirigent-history/src/lib.rs` | PI23 (W4) | none |
| `crates/dirigent-ui/src/state.rs` | PI0 (W0, no-op arm) | PI13 (W6), PI25 (W7) |
| `crates/dirigent-ui/src/lib.rs` | PI13 (W6) | PI25 (W7) |
| `docs/ARCHITECTURE.md` | PI0 (W0) | PI19 (W5) |
| `docs/FEATURES.md` | PI19 (W5, status line) | none |

Rule: a task that needs a file it does not own stops and reports (tasks-1 rules). The parent merges each wave before
starting the next and regenerates `Cargo.lock`.

## Open product questions

1. Operator commands (`healthcheck`, `token rotate`, `agents`) keep their name on the server binary? Proposed: yes (D8).
2. Webhooks as a follow-up after polling ships (D2). Proposed: yes, separate plan.
3. `dirigent prices update` (refresh of the price file by an explicit user command) in scope for PI, or a later phase? Proposed: later phase (D12).
4. Day boundaries for `usage_daily`: local timezone of the record, or UTC? Proposed: local timezone of the machine running the server, shown in the UI.
5. Auto-pickup of forge issues: default off, per-forge label rule (PI14). Confirm the label name is user-chosen and not hard-coded.
6. Forge token storage: one token per forge account (current design) or a shared token per host? Proposed: per account (D3).
7. Permission requests in `dirigent ask`: `--auto-deny` as the only mode, or an interactive prompt on a terminal? Proposed: auto-deny only (D9).
