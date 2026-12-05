# P3 scheduling tasks, part 1: contract, scheduler core, Automations (CS0-CS6)

Design: [P3-sched.md](P3-sched.md) (decisions D1-D10, layout section 3, types section 4, routes section 5).
Parts 2-5: [P3-sched-tasks-2.md](P3-sched-tasks-2.md) (CS7-CS9), [-3](P3-sched-tasks-3.md) (CS10-CS12), [-4](P3-sched-tasks-4.md) (CS13-CS14), [-5](P3-sched-tasks-5.md) (CS15-CS16).

## Rules for every task

- Follow [../../AGENTS.md](../../AGENTS.md) and the builder brief. Branch `feat/MA-05-automations` (CS0-CS6 unless noted),
  Conventional Commit naming the task, for example `feat(sched): cron parser (CS1)`.
- Tests never use the network, the wall clock or the user's git config. Time is injected (`now` argument); the fake agent
  (`dirigent-fake-agent`) stands in for every driver.
- Source files under 300 lines, one write call under 200 lines, no `unwrap`/`expect` outside tests, every public item documented.
- Models: Haiku unless marked Sonnet. Sizes: S up to 300 changed lines, M up to 700, L up to 1,200.
- A task that needs a file it does not own stops and reports.

## Wave table

| Wave | Tasks | Model | Size |
|---|---|---|---|
| 0 | CS0 | Haiku | S |
| 1 | CS2 (zone and DST, owns `zone.rs`) | Haiku | S |
| 2 | CS1 (cron parser and `next_after`, owns `cron.rs`) | Haiku | M |
| 3 | CS3 (store, leases), CS4 (automation model and validation) | Sonnet (CS3), Haiku (CS4) | M, S |
| 4 | CS5 (scheduler runner), CS6 (run history and merged list) | Sonnet (CS5), Haiku (CS6) | M, S |

CS3 and CS5 are concurrency cores (claims, leases, restart sweep), so they are Sonnet. Two tasks of one wave never own the same file:
the DST rules live in `zone.rs` (CS2), so CS1 can build `next_after` on them without a shared file.

## CS0 Contract and crate shell (Haiku; S; wave 0; needs: none)

Creates: `crates/dirigent-sched/Cargo.toml`, `crates/dirigent-sched/src/{lib,cron,automation,store,runner,history}.rs`
(each an empty module with its `//!` doc, except `lib.rs`, which declares the modules and `SchedError`).
`crates/dirigent-types/src/automation.rs`, `crates/dirigent-types/tests/automation.rs`,
`crates/dirigent-types/tests/golden_automation/automation.json`, `crates/dirigent-types/tests/golden_automation/schedule_row.json`.
Modifies: `crates/dirigent-types/src/lib.rs` (`mod automation;` and `pub use automation::{Automation, AutomationDraft,
RunState, ScheduleRow, ScheduleSource};`), `Cargo.toml` (member `crates/dirigent-sched`; `[workspace.dependencies]` lines
`dirigent-sched`, `croner = "=5.0.1"`, `chrono = "=<pinned>"`, `chrono-tz = "=<pinned>"`, pinned to the versions resolved
by `cargo add` at build time and recorded in the commit body), `docs/ARCHITECTURE.md` (the `dirigent-sched` row stays, and a
note line that `dirigent-sched` depends on `dirigent-drivers`, `dirigent-store`, `dirigent-types`).

Behaviour: the types of P3-sched.md section 4 with serde (`camelCase` fields, `RunState` as `snake_case`), `Default` for
none, `Automation` and `ScheduleRow` documented. `SchedError` (thiserror): `InvalidCron`, `InvalidZone`, `NotFound`,
`Store`, `Driver`. `croner` and `chrono-tz` are dependencies of `dirigent-sched` only; `dirigent-types` stays serde-only.

Acceptance tests:

1. Each type round-trips through `serde_json` with a hand-built value.
2. Golden files: `to_string_pretty` of `Automation` and `ScheduleRow` equals the committed JSON files byte for byte.
3. `cargo check -p dirigent-types --target wasm32-unknown-unknown` succeeds and `cargo tree -p dirigent-types` contains no
   `tokio`, `croner` or `chrono-tz`.
4. `cargo clippy -p dirigent-sched -p dirigent-types --all-targets -- -D warnings` passes.
5. `[M]` rename `ScheduleSource::Prime` to `ScheduleSource::Heartbeat`: test 2 fails (golden file mismatch).

Done when: tests 1-5 pass; `just fmt-check`.

## CS1 Cron parser and next-run computation (Haiku; M; wave 1; needs: CS0)

Needs: CS0, CS2 (`zone.rs`: `resolve_zone`, gap and overlap rules).
Creates: `crates/dirigent-sched/tests/cron.rs`, `crates/dirigent-sched/tests/fixtures/cron_cases.txt` (one case per line:
expression, zone, `after`, expected next instant or `none`).
Modifies: `crates/dirigent-sched/src/cron.rs`.

Behaviour: `pub fn parse(expr: &str) -> Result<CronSchedule, SchedError>` wraps `croner::Cron` with the five-field
standard syntax (minute hour day month weekday). `pub fn next_after(s: &CronSchedule, after: DateTime<Utc>, zone: Tz)
-> Option<DateTime<Utc>>` returns the first occurrence strictly after `after`, evaluated in `zone`, converting each local
candidate with the `zone.rs` rules. Expressions with a seconds field are rejected with `InvalidCron`. Expressions that
never fire (for example `0 0 31 2 *`) return `None`. No function reads the clock.

Acceptance tests:

1. `parse("*/15 * * * *")` is ok; `parse("0 0 * *")` (four fields) and `parse("* * * * * *")` (six fields) are
   `InvalidCron`.
2. Every row of `cron_cases.txt` (at least 40 rows, covering month ends, leap day, weekday ranges, `@daily` alias
   rejected by a row) gives the expected instant.
3. `next_after` is strictly monotonic: for `*/5 * * * *` starting at a fixed instant, 1,000 successive calls each return a
   later instant than the previous one.
4. `0 0 31 2 *` returns `None` for 2026.
5. `[M]` replace the `strictly after` comparison with `>=`: test 3 fails (an instant fires twice).

Done when: tests 1-5 pass; clippy clean for `dirigent-sched`.

## CS2 Timezone and DST rules (Haiku; S; wave 1; needs: CS0)

Creates: `crates/dirigent-sched/tests/dst.rs`.
Modifies: `crates/dirigent-sched/src/zone.rs` (shell created in CS0 is not required: CS0 creates an empty `zone.rs` module
and lists it in `lib.rs`; CS2 fills it).

Behaviour: `pub fn resolve_zone(name: &str) -> Result<Tz, SchedError>` accepts IANA names (`Europe/Berlin`), rejects `CET`
offset shorthands and empty strings with `InvalidZone`. `pub fn local_to_utc(local: NaiveDateTime, zone: Tz) ->
Option<DateTime<Utc>>` applies the gap and overlap rules below; CS1 calls it for every candidate. DST rules (D3): a local time that falls in the spring gap fires at the first instant after the gap; a local
time that occurs twice in the autumn overlap fires once, at its first occurrence. Both rules are pinned in tests.

Acceptance tests:

1. `resolve_zone("Europe/Berlin")` is ok; `"CET"`, `""`, `"Mars/Olympus"` are `InvalidZone`.
2. Spring gap: `30 2 * * *` in `Europe/Berlin` on 2027-03-28 fires at 03:00 CEST (01:00 UTC).
3. Autumn overlap: `30 2 * * *` in `Europe/Berlin` on 2027-10-31 fires once, at 00:30 UTC.
4. A UTC zone (`UTC`) on the same expression fires at 02:30 on both dates (no DST shift).
5. `[M]` remove the gap-forward branch so a spring-gap time is skipped: test 2 fails.

Done when: tests 1-5 pass; clippy clean.

## CS3 Store, claims and leases (Sonnet; M; wave 3; needs: CS1, CS2)

Creates: `crates/dirigent-store/src/migrations/sched_0001.sql` (or the next `MIGRATIONS` entry, numbered by contract
section 7), `crates/dirigent-sched/tests/store.rs`.
Modifies: `crates/dirigent-sched/src/store.rs`, `crates/dirigent-store/src/migrations.rs` (one `MIGRATIONS` entry),
`crates/dirigent-sched/src/lib.rs` (one `pub use` line).

Behaviour: table `automations (id TEXT PRIMARY KEY, name, prompt, agent_json, cwd, zone, cron NULL, enabled, next_run_utc
NULL, last_run_utc NULL, created_at, updated_at)` and `sched_runs (id, automation_id, fire_at_utc, state, lease_owner,
lease_until, started_at, finished_at, error NULL, UNIQUE(automation_id, fire_at_utc))`. `AutomationStore::claim_due(now,
owner, lease)` atomically inserts a `running` row for every enabled automation whose `next_run_utc <= now`, advances
`next_run_utc` to the next occurrence in the same transaction, and returns the claimed fires. A claim that violates the
unique key returns no fire (no double fire). `sweep_interrupted(now)` marks `running` rows with an expired lease as
`interrupted` and does not reschedule them (D4). Database calls run through `spawn_blocking`.

Acceptance tests:

1. Setup: two enabled automations due at `t`, one disabled. `claim_due(t, "a", 60s)` returns exactly two fires; a second
   call at `t` returns none.
2. Two owners racing: two threads call `claim_due` at the same instant for the same automation; exactly one fire is
   inserted (test runs 200 iterations).
3. `sweep_interrupted(t + 120s)` on a run with lease until `t+60s` sets `interrupted`; a run with a live lease is untouched.
4. `next_run_utc` after a claim equals `next_after` of the old value (checked against CS1).
5. `[M]` drop the `UNIQUE` constraint: test 2 fails (duplicate fires inserted).

Done when: tests 1-5 pass; `just fmt-check`; clippy for `dirigent-sched dirigent-store`.

## CS4 Automation model and validation (Haiku; S; wave 3; needs: CS0, CS1, CS2)

Creates: `crates/dirigent-sched/tests/automation.rs`.
Modifies: `crates/dirigent-sched/src/automation.rs`.

Behaviour: `AutomationDraft::validate(&self) -> Result<(), SchedError>`: name 1-120 characters without control characters;
prompt 1-20,000 characters; `zone` parsed with `resolve_zone`; `cron` optional, if set parsed with `parse`; `cwd` must be
absolute (the project-root check happens in the server, CS5 does not touch the filesystem). `Automation::from_draft(draft,
now)` computes `next_run_utc` with `next_after(now, zone)`; a draft with no `cron` is on demand only (`next_run_utc` None).
Pause and resume toggle `enabled` and recompute `next_run_utc` (resume from `now`, not from the paused time, so a resumed
job does not burst).

Acceptance tests:

1. A valid draft validates; name of 121 characters, empty prompt, zone `CET`, cron `0 0 * *` each fail with the right error.
2. `from_draft` with `*/10 * * * *` at a fixed `now` gives the next multiple of 10 minutes.
3. Resume after 3 days paused gives `next_run_utc` in the future of `now` (no burst, one next fire).
4. An on-demand draft (no cron) has `next_run_utc == None`.
5. `[M]` compute resume from the paused time instead of `now`: test 3 fails.

Done when: tests 1-5 pass; clippy clean.

## CS5 Scheduler runner: tick, fire, finish (Sonnet; M; wave 4; needs: CS3, CS4)

Creates: `crates/dirigent-sched/tests/runner.rs`, `crates/dirigent-sched/tests/support/fake_driver.rs` (wraps
`dirigent-fake-agent`, scripted replies, never a model call).
Modifies: `crates/dirigent-sched/src/runner.rs`, `crates/dirigent-sched/Cargo.toml` (dev-dependency on
`dirigent-fake-agent`, exact version).

Behaviour: `pub struct Scheduler { store, drivers, owner, lease }` with `pub async fn tick(&self, now) -> TickReport`
(sweep, claim, spawn one task per fire, no blocking on the runtime). `pub async fn run_now(&self, id) -> Result<RunId>` for
on-demand runs. A fire runs the automation's prompt through `AgentDriver` as a new conversation (D5), records the session
id on the run, and sets `state` to `succeeded` or `failed` with the error text. `tick` never sleeps; the production loop
(`pub async fn run_loop(self, shutdown)`) sleeps until the earliest `next_run_utc` (`tokio::time::sleep_until`), not on
a poll (ARCHITECTURE.md section 7).

Acceptance tests:

1. Setup: fake driver scripted to answer `ok`. Automation due at `t`. `tick(t)` gives one `succeeded` run with a session id.
2. Fake driver scripted to fail; `tick(t)` gives a `failed` run with the error text; `next_run_utc` still advances.
3. Shutdown during a run: the run's lease expires; after restart `sweep_interrupted` marks it `interrupted` and the
   fake driver is called exactly once in total (no replay).
4. `run_now` on a disabled automation runs it once and does not change `next_run_utc`.
5. `[M]` remove the lease check from `sweep_interrupted`: test 3 fails (the live run is marked interrupted).

Done when: tests 1-5 pass; clippy clean; `cargo test -p dirigent-sched` with `--test-threads=1` and default both pass.

## CS6 Run history and the merged schedule list (Haiku; S; wave 4; needs: CS3, CS5)

Creates: `crates/dirigent-sched/tests/history.rs`, `crates/dirigent-sched/tests/heartbeat.rs`.
Modifies: `crates/dirigent-sched/src/history.rs`, `crates/dirigent-sched/src/heartbeat.rs` (new file: `heartbeat` is in the
design layout table as a module; CS6 creates it, and `Hermes` and `Prime` reads are added in CS7, see tasks-2).
`crates/dirigent-sched/src/lib.rs` (one `pub mod` line).

Behaviour: `pub fn list_runs(store, automation_id, cursor, limit) -> Page<Run>` keyset-paginated by `fire_at_utc` descending,
limit 1-100 (default 20). `pub fn merged_rows(automations: &[Automation], hermes: &[ScheduleRow], prime: &[ScheduleRow])
-> Vec<ScheduleRow>` sorts by `next_run_utc` ascending with `None` last, then by `label`. Hermes rows come from
`AgentRequest::Schedules` in `dirigent-drivers` (read-only, no copy into the store; D1). This task only defines the pure
merge; the driver call is wired in CS7.

Acceptance tests:

1. Ten runs, `limit 4`: three pages, cursor stable when a new run is inserted at the top between page 1 and 2 (no duplicate,
   no skip).
2. Merge: an automation with `next_run_utc` 10:00, a Hermes row 09:00, a Prime row with no next run: order is Hermes,
   automation, Prime.
3. `limit 0` and `limit 101` are rejected with a validation error.
4. `[M]` sort `None` first instead of last: test 2 fails.

Done when: tests 1-4 pass; clippy clean.
