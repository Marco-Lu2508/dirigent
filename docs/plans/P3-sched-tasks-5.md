# P3 scheduling tasks, part 5: server routes, end-to-end proof, task and ownership tables (CS15-CS16)

Design: [P3-sched.md](P3-sched.md) (section 5 routes, section 6 security). Parts: [1](P3-sched-tasks-1.md) (CS0-CS6),
[2](P3-sched-tasks-2.md) (CS7-CS9), [3](P3-sched-tasks-3.md) (CS10-CS12), [4](P3-sched-tasks-4.md) (CS13-CS14).

## CS15 Server routes for Automations, schedules, personal, push (Haiku; M; wave 7; needs: CS5, CS6, CS10, CS12)

Creates: `crates/dirigent-server/src/schedules_api.rs` (routes for `/api/v1/automations*` and `/api/v1/schedules`,
including `GET /api/v1/automations/preview`), `crates/dirigent-server/src/personal_api.rs` (`/api/v1/personal*`),
`crates/dirigent-server/src/push_api.rs` (`/api/v1/push/*`), `crates/dirigent-server/tests/sched_routes.rs`.
Modifies: `crates/dirigent-server/src/api.rs` (one `.merge(schedules_api::router())` line and one per new module, appended
after the last existing merge; grep `merge(` first), `crates/dirigent-server/src/lib.rs` (`mod` lines), `crates/dirigent-server/src/app.rs`
(`AppState` gets a `sched: Arc<dirigent_sched::Scheduler>` field, the builder call is added after the listener is bound
so the scheduler starts lazily; D-budget cold start in P3-sched.md section 7), `crates/dirigent-server/Cargo.toml`
(dependency on `dirigent-sched`).

Behaviour:
- Each handler is a thin wrapper: parse, call `dirigent-sched`, map `SchedError` to the existing error type in
  `crates/dirigent-server/src/error.rs` (grep for the enum; do not add a second error type).
- `cwd` check: the handler resolves the path, follows symlinks and requires the result to be under a configured project
  root using the existing guard in `crates/dirigent-server/src/projects.rs` (grep the function name in CS15; the design
  names the module, not the function). A `cwd` that fails the check is `400`, not `404`.
- Write routes require the CSRF token used by the other write routes (grep the existing check in
  `crates/dirigent-server/src/auth.rs`).
- Push routes: `POST /api/v1/push/subscriptions` calls CS12's `add_subscription` (rejects non-https and private hosts);
  the endpoint URL is never logged.
- Hand-off route: `POST /api/v1/personal/handoff` accepts only the `Conversation` variant (Q2); any other value is `400`.
- Auth: every route sits behind the existing auth layer. CS15 adds no unauthenticated route.
  **Security:** the push VAPID public-key route is unauthenticated in the design text of P3-sched.md section 5 ("behind the
  existing auth layer" applies to all routes). CS15 keeps it behind auth as well; the browser fetches it after login. If
  Q3 decides otherwise, the route changes in one line.

Acceptance tests:

1. Setup: test server with auth, a project root `/tmp/x-root` (temp dir), fake agent. Action: `POST /api/v1/automations`
   with a valid draft and `cwd` inside the root. Expectation: `200` with the saved `Automation`; `GET /api/v1/schedules`
   lists it with source `automation`.
2. Setup: same, `cwd` is a symlink inside the root that points outside. Expectation: `400`; nothing stored.
3. Setup: `POST /api/v1/automations` without the CSRF token. Expectation: `403` (or the status the other write routes use;
   the test reads the expected code from an existing write route test, it is not guessed).
4. Setup: `GET /api/v1/automations/preview?expr=30 2 * * *&zone=Europe/Berlin`. Expectation: five instants, the first is the
   next `02:30` local; `expr=0 0 * *` returns `400`.
5. Setup: `POST /api/v1/push/subscriptions` with `http://` endpoint. Expectation: `400`; the endpoint is absent from the
   server log output (log captured in the test).
6. Setup: `POST /api/v1/personal/handoff` with `{"task": ...}`. Expectation: `400` (Q2).
7. Setup: unauthenticated `GET /api/v1/automations`. Expectation: the same status as the other `/api/v1/*` routes for an
   anonymous request (test compares with an existing route, not a hard-coded code).
8. `[M]` skip the project-root check in `schedules_api.rs`: test 2 fails.

Done when: tests 1-8 pass; `cargo test -p dirigent-server`; clippy clean; cold-start measurement from `dirigent-bench` still
under 50 ms (ARCHITECTURE.md section 7) recorded in the commit body.

## CS16 End-to-end proof with fake agents (Sonnet; M; wave 9; needs: CS13, CS14, CS15)

Creates: `crates/dirigent-server/tests/sched_e2e.rs` (one test file, real router, real `Scheduler`, real `SecretStore` in a
temp data dir), `crates/dirigent-server/tests/fixtures/e2e_scenario.json` (fake Prime and fake Hermes scripted replies).
Modifies: none outside the test tree. If the test needs a hook, the task stops and reports (no production change in CS16).

Behaviour: the test drives the real HTTP router with `reqwest`-free `tower::ServiceExt` calls and asserts this sequence:
1. Create an Automation (`*/5 * * * *`) and an on-demand one; both appear in `GET /api/v1/schedules`.
2. Advance the injected clock to the first due time; `tick` runs; the run appears in `GET /api/v1/automations/{id}/runs`
   with state `succeeded` and a session id.
3. Simulate a crash (drop the scheduler mid-run, keep the database); restart; the run is `interrupted`, the fake driver saw
   one call (CS5 test 3, end to end).
4. Personal agent: `PUT /api/v1/personal`, `POST /api/v1/personal/handoff` (Conversation), `POST /api/v1/personal/compact`;
   timeline lists the entries in `seq` order.
5. Push: register a subscription to a recording `PushSender`; a `TurnEnd` event produces one recorded send with the payload
   keys of CS12.
6. Fake Prime with one heartbeat: `GET /api/v1/schedules` lists it with source `prime` (CS7 read path).

Acceptance tests:

1. Run the sequence above: all six steps pass in one `cargo test -p dirigent-server --test sched_e2e` run.
2. Run it three times in a row: identical outcome (no timing flake; the clock is injected).
3. Setup: the fake Prime daemon returns a protocol error on `HeartbeatsList`. Expectation: step 6 is replaced by an error
   entry for `prime` and step 1 still passes.
4. `[M]` make the scheduler fire the same fire twice (remove the claim's unique key in the test database schema copy):
   the run count in step 2 becomes 2 and test 1 fails.
5. Manual, not automated: the browser run of the UI with a real push service (P3-sched.md section 9).

Done when: tests 1-4 pass; `cargo test --workspace` runs the new test; the manual check is listed as not automated in the
PR description.

## Task table

| Id | Title | Size | Model | Wave | Needs |
|---|---|---|---|---|---|
| CS0 | Contract and crate shell | S | Haiku | 0 | none |
| CS2 | Timezone and DST rules | S | Haiku | 1 | CS0 |
| CS1 | Cron parser and next_after | M | Haiku | 2 | CS0, CS2 |
| CS3 | Store, claims, leases | M | Sonnet | 3 | CS1, CS2 |
| CS4 | Automation model and validation | S | Haiku | 3 | CS0, CS1, CS2 |
| CS5 | Scheduler runner | M | Sonnet | 4 | CS3, CS4 |
| CS6 | Run history and merged list | S | Haiku | 4 | CS3, CS5 |
| CS7 | Prime and Hermes read path | M | Haiku | 5 | CS6 |
| CS9 | Personal store and memory files | M | Sonnet | 5 | CS3, CS4 |
| CS8 | Heartbeat and goal commands | M | Haiku | 6 | CS7 |
| CS10 | Personal turns, hand-off, compaction | M | Sonnet | 6 | CS9 |
| CS12 | Push store, VAPID, notifier | M | Sonnet | 6 | CS9 |
| CS11 | ADR 0003 and service worker | S | Haiku | 7 | CS12 (names only) |
| CS15 | Server routes | M | Haiku | 7 | CS5, CS6, CS10, CS12 |
| CS13 | UI: schedules, personal, push | L | Haiku | 8 | CS15, CS11 |
| CS14 | Benchmarks, user docs, budget gate | S | Haiku | 8 | CS5, CS8, CS10, CS12 |
| CS16 | End-to-end proof | M | Sonnet | 9 | CS13, CS14, CS15 |

Model per wave: CS1 is Haiku as the parser is a thin wrapper over `croner` (D2); the Sonnet tasks are the concurrency
cores (CS3, CS5), the personal memory and turn logic (CS9, CS10) and the push fan-out (CS12), as in P3-sched.md.

## File ownership (no file is owned by two tasks of one wave)

| Wave | Task | Owned files |
|---|---|---|
| 0 | CS0 | `crates/dirigent-sched/Cargo.toml`, `crates/dirigent-sched/src/{lib,cron,automation,store,runner,history,zone,heartbeat,notify}.rs` (empty shells), `crates/dirigent-types/src/{automation,lib}.rs`, root `Cargo.toml`, `docs/ARCHITECTURE.md` |
| 1 | CS2 | `crates/dirigent-sched/src/zone.rs`, `crates/dirigent-sched/tests/dst.rs` |
| 2 | CS1 | `crates/dirigent-sched/src/cron.rs`, `crates/dirigent-sched/tests/cron.rs`, `tests/fixtures/cron_cases.txt` |
| 3 | CS3 | `crates/dirigent-sched/src/store.rs`, `crates/dirigent-store/src/migrations.rs` (one entry), `crates/dirigent-store/migrations/0004_sched.sql` (number from the actual list at merge), `crates/dirigent-sched/tests/store.rs` |
| 3 | CS4 | `crates/dirigent-sched/src/automation.rs`, `crates/dirigent-sched/tests/automation.rs` |
| 4 | CS5 | `crates/dirigent-sched/src/runner.rs`, `tests/runner.rs`, `tests/support/fake_driver.rs` |
| 4 | CS6 | `crates/dirigent-sched/src/history.rs`, `tests/history.rs`, `tests/heartbeat.rs` (merge only) |
| 5 | CS7 | `crates/dirigent-sched/src/heartbeat.rs` (moved to `heartbeat/mod.rs` by CS8), `tests/read_path.rs`, `tests/fixtures/prime_heartbeats.json`, `crates/dirigent-fake-prime/scenarios/heartbeats.json` |
| 5 | CS9 | `crates/dirigent-sched/src/personal/mod.rs`, `personal/memory.rs`, `tests/personal_store.rs`, `crates/dirigent-store/migrations/0005_personal.sql` (number at merge) |
| 6 | CS8 | `crates/dirigent-sched/src/heartbeat/commands.rs`, `heartbeat/mod.rs` (move), `tests/heartbeat_commands.rs` |
| 6 | CS10 | `crates/dirigent-sched/src/personal/handoff.rs`, `personal/mod.rs` (CS9 file, CS10 edits), `tests/personal_turns.rs` |
| 6 | CS12 | `crates/dirigent-sched/src/notify.rs`, `tests/notify.rs`, `crates/dirigent-store/migrations/0006_push.sql`, `crates/dirigent-server/src/agent_events.rs` (one hook) |
| 7 | CS11 | `docs/adr/0003-service-worker.md`, `crates/dirigent-ui/assets/sw.js`, `crates/dirigent-server/tests/sw_contract.rs` |
| 7 | CS15 | `crates/dirigent-server/src/{schedules_api,personal_api,push_api,api,lib,app}.rs`, `crates/dirigent-server/Cargo.toml`, `tests/sched_routes.rs` |
| 8 | CS13 | `crates/dirigent-ui/src/{schedules,personal,push}/`, `crates/dirigent-ui/src/state.rs`, `crates/dirigent-ui/src/nav.rs`, `crates/dirigent-ui/tests/{schedules_view,personal_view}.rs` |
| 8 | CS14 | `docs/user/schedules.md`, `crates/dirigent-bench/` (bench file and Cargo.toml), `docs/ARCHITECTURE.md` section 7, `docs/FEATURES.md` status column |
| 9 | CS16 | `crates/dirigent-server/tests/sched_e2e.rs`, `tests/fixtures/e2e_scenario.json` |

Shared files across waves are allowed only when the waves differ: `crates/dirigent-sched/src/personal/mod.rs` (CS9 then
CS10), `crates/dirigent-sched/src/heartbeat*` (CS7, CS8), `crates/dirigent-store/src/migrations.rs` (CS3, CS9, CS12), each
in strictly later waves. `docs/ARCHITECTURE.md` is touched by CS0 (wave 0) and CS14 (wave 8).

## Open product questions

Answered by the user before wave 0; the plan states a default for each.

1. Cron parser: `croner` 5.0.1 vs `cron` crate. Default: croner (D2); confirm `chrono-tz` version and feature at CS0.
2. Personal agent hand-off: `Conversation` only (default), or a kanban `Task` target too? A kanban crate is not in the plan.
3. VAPID public-key route: behind auth (default, security section 6) or public so the login page can register push?
4. Hermes timezone: Dirigent leaves Hermes cron zones to Hermes (default, risk R1), or should the UI ask Hermes for a zone?
5. Automation retention: keep all `sched_runs` forever (default), or cap per Automation (for example 500)?
6. Push: is an opt-in toggle per device enough, or should a per-session mute exist (default: no mute in P3)?
