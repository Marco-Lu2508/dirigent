# P3 scheduling tasks, part 4: UI, benchmarks and user docs (CS13-CS14)

Design: [P3-sched.md](P3-sched.md) (section 8 UI structure, section 7 budgets). Parts: [1](P3-sched-tasks-1.md) (CS0-CS6),
[2](P3-sched-tasks-2.md) (CS7-CS9), [3](P3-sched-tasks-3.md) (CS10-CS12), [5](P3-sched-tasks-5.md) (CS15-CS16, wave and
ownership tables for all tasks). Rules for every task are the same as in part 1.

Additional rules for part 4:

- UI tasks call only the routes of P3-sched.md section 5. They do not call `dirigent-sched` directly (the UI is WASM; the
  crate does not compile there).
- Every UI task names the existing state hook it extends. Before a task edits `crates/dirigent-ui/src/state.rs`, it greps
  the `GlobalEvent` enum; at plan time no `enum GlobalEvent` was found in `crates/dirigent-ui/src` (verify in CS13, and stop
  and report if the event hub has another name).
- The WebAssembly size budget (ARCHITECTURE.md section 7, under 2 MB compressed) is measured after CS13 and recorded in the
  CS13 commit body.

## CS13 UI: schedules, personal agent, push toggle (Haiku; L; wave 8; needs: CS15, CS11)

Note: CS13 is the largest UI task. It is size L (under 1,200 changed lines) and may be split by the builder into CS13a
(schedules) and CS13b (personal and push) if it exceeds 1,200 lines; the split is recorded in the PR, not in this plan.

Creates:
- `crates/dirigent-ui/src/schedules/mod.rs` (merged list: source badge `automation | hermes | prime`, next run in the
  Automation's zone, pause/resume and run-now buttons; Hermes and Prime rows show no zone, per risk R1).
- `crates/dirigent-ui/src/schedules/automation_form.rs` (name, prompt, agent, cwd, zone picker, cron field; calls
  `GET /api/v1/automations/preview?expr=&zone=` for the live next-five preview; the route is in CS15).
- `crates/dirigent-ui/src/schedules/runs.rs` (run history with state chip: `running | succeeded | failed | interrupted |
  skipped`).
- `crates/dirigent-ui/src/personal/mod.rs` (persona, rules, brain selector, compact button, hand-off dialog with the
  `Conversation` option only, per Q2 in tasks-3).
- `crates/dirigent-ui/src/personal/timeline.rs` (timeline list, cursor paging on `GET /api/v1/personal/timeline`).
- `crates/dirigent-ui/src/push/mod.rs` (enable toggle, permission request, subscription registration through
  `GET /api/v1/push/vapid-public-key` and `POST /api/v1/push/subscriptions`; the service worker is registered from
  `sw.js`, CS11).
- `crates/dirigent-ui/tests/schedules_view.rs`, `crates/dirigent-ui/tests/personal_view.rs` (pure view-model tests: the
  formatting of rows and chips, no browser).
Modifies:
- `crates/dirigent-ui/src/state.rs`: one arm per new event variant, appended last (`Schedules(ScheduleEvent)`,
  `Personal(PersonalEvent)`), so existing arms keep their order.
- `crates/dirigent-ui/src/lib.rs` or the module root that declares UI modules: `mod schedules; mod personal; mod push;`
  (exact file to be grepped in CS13; one line each).
- `crates/dirigent-ui/src/nav.rs` (or the existing navigation module, to be grepped): one entry per new screen.

Behaviour:
- The Schedules screen loads `GET /api/v1/schedules` and renders `ScheduleRow` values. A `SourceError` from the response is
  shown as a banner with the source name; the rest of the list stays visible (CS7 contract).
- Run now and pause/resume call the routes of section 5 with the CSRF token used by the other write routes (grep the
  token helper in `crates/dirigent-ui/src`; do not invent a new one).
- The automation form validates on the client only for emptiness and length (server is the authority, CS4 rules).
  The zone picker lists IANA names from the server (`GET /api/v1/schedules` does not carry zones; the picker uses a
  fixed list from `crates/dirigent-ui/src/schedules/zones.rs` created in this task, one string per zone, not generated
  from the browser).
- Push toggle: calling `Notification.requestPermission()` only after a user click (no prompt on page load). On denial,
  the toggle shows the state and does nothing else.
- Accessibility: every control has a label; the state chips carry text, not colour alone; the list is a `<table>` with
  `<th scope>`.

Acceptance tests:

1. Setup: view model built from two Automations (one paused) and one Hermes row. Action: render the list model. Expectation:
   three rows in `next_run_utc` order (CS6 merge); paused row shows the text `Paused`, not only a colour.
2. Setup: a `SourceError { source: prime }` in the response. Expectation: banner text names `prime`; Automation and Hermes
   rows still present.
3. Setup: cron field `30 2 * * *`, zone `Europe/Berlin`. Action: form submit model. Expectation: the request body equals the
   draft shape of section 4 with `zone = "Europe/Berlin"`; prompt over 20,000 characters shows an inline error and no request.
4. Setup: personal view with brain `agent A`, a timeline of three entries. Expectation: the hand-off dialog offers only
   `Conversation`; the `Task` option is absent (Q2).
5. Setup: push toggle state `denied`. Action: click toggle. Expectation: no call to `requestPermission` and no
   `POST /api/v1/push/subscriptions`.
6. `[M]` render the Hermes row with the `automation` source badge: test 1 fails.
7. Size check: `wasm-opt`-compressed `.wasm` of `dirigent-ui` is under 2 MB; the measured value is in the commit body.

Done when: tests 1-7 pass; `cargo test -p dirigent-ui`; clippy clean for `dirigent-ui`; `just fmt-check`.

## CS14 Benchmarks, user docs and the budget gate (Haiku; S; wave 8; needs: CS5, CS8, CS10, CS12)

Creates: `docs/user/schedules.md` (user guide: Automations, the merged list, Hermes and Prime rows and where they are
managed, personal agent, notifications and how to turn them off; no screenshots; under 300 lines).
`crates/dirigent-bench/benches/sched.rs` (or the existing bench layout; grep `crates/dirigent-bench` first, the bench
harness file name is decided in CS14, not assumed here).
Modifies: `crates/dirigent-bench/Cargo.toml` (bench target, exact dev-dependency versions only), `docs/ARCHITECTURE.md`
section 7 (one row per new case with the measured p95 from the reference machine, and the regression gate stated as 10 %).
`docs/FEATURES.md` rows MA-05, MA-06, MA-07, PLAT-03: status column only, no prose.

Behaviour:
- `sched_tick_1000_automations`: 1,000 enabled Automations, one `tick(now)` with no fires due, p95 under 5 ms (budget
  P3-sched.md section 7).
- `cron_next_after`: 10,000 expressions from a fixed fixture (`crates/dirigent-sched/tests/fixtures/cron_cases.txt` reused
  and extended to 10,000 by repetition with varied zones), total time recorded; the regression gate is 10 % against the
  previous recorded value.
- Idle RSS case: the existing `dirigent-bench` idle RSS measurement must still be under 60 MB with the scheduler running
  and zero Automations.
- Docs: `docs/user/schedules.md` describes the behaviour in section 2 D4-D7 without internal names (no `sched_runs`, no
  table names); the DST rule (D3) is stated in one paragraph with the two examples from CS2.

Acceptance tests:

1. Setup: fixture of 1,000 Automations. Action: `cargo bench -p dirigent-bench sched_tick_1000_automations`. Expectation: p95
   under 5 ms on the reference machine; the result is written to the commit body.
2. Setup: `cron_next_after` fixture. Action: run the bench twice. Expectation: second run within 10 % of the first.
3. Setup: idle server, zero Automations. Action: idle RSS case. Expectation: under 60 MB.
4. Setup: `docs/user/schedules.md` present. Action: `grep -n "sched_runs\|personal_timeline\|UNIQUE" docs/user/schedules.md`.
   Expectation: no matches (internal names stay out of user docs).
5. Setup: the DST example in the doc. Expectation: the two times equal the test values in CS2 (`2027-03-28` gap fires at
   03:00 CEST; `2027-10-31` overlap fires once at 00:30 UTC).
6. `[M]` raise the tick bench input to 10,000 Automations without changing the budget: test 1 fails.

Done when: tests 1-6 pass; `cargo bench -p dirigent-bench` runs in CI-equivalent mode (`--test` flag, no timing) without
error; `docs/ARCHITECTURE.md` section 7 lists the three new cases; the reference machine is named in the commit body.
