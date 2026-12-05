# P3 scheduling and always-on: MA-05, MA-06, MA-07, PLAT-03

Status: plan, 2026-12-05, against `main` at `a067fea`. Branch `design/P3-sched`. Task ids use the prefix `CS`.
Task files: [P3-sched-tasks-1.md](P3-sched-tasks-1.md) (CS0-CS6, dirigent-sched core and server routes),
[P3-sched-tasks-2.md](P3-sched-tasks-2.md) (CS7-CS9), [P3-sched-tasks-3.md](P3-sched-tasks-3.md) (CS10-CS12), [P3-sched-tasks-4.md](P3-sched-tasks-4.md) (CS13-CS14), [P3-sched-tasks-5.md](P3-sched-tasks-5.md) (CS15-CS16, wave and ownership tables).
Features: [FEATURES.md](../FEATURES.md) rows MA-05, MA-06, MA-07, PLAT-03. Crate layering: [ARCHITECTURE.md](../ARCHITECTURE.md) section 2.

## 1. Findings (with paths)

- `dirigent-types` already has the schedule contract: `ScheduledJob`, `ScheduleDraft` (optional `id`, so create and update share
  one shape), `ScheduleAction` (`Pause`, `Resume`, `RunNow`, `Stop`, `Delete`), `ScheduleRun`, `ScheduleRunStatus`,
  `ScheduleStatus`, `ScheduleDelivery` (`crates/dirigent-types/src/schedule.rs`). Re-exported from `lib.rs:70`.
- `AgentRequest::{Schedules, SaveSchedule, ScheduleAction, ScheduleRuns}` (`crates/dirigent-types/src/agent.rs:102`) are the
  driver-side verbs. `AgentCapabilities.heartbeats` (`agent.rs:73`) says whether an agent has heartbeats.
- `SessionDetail.heartbeat: Option<ScheduledJob>` (`detail.rs:47`), `SessionEventKind::HeartbeatUpdated` (`event.rs:136`),
  `ExtraState::Heartbeat` (`extras.rs:215`), goal state in `extras.rs` (`GoalState`, `ScheduleDelivery` import).
- Hermes is already scheduled: `crates/dirigent-drivers/src/hermes/admin/cron.rs` maps `/api/cron/jobs`, `/pause`,
  `/resume`, `/trigger`, `/cancel`, `DELETE`, `/runs` onto the same shape. Hermes returns a bare JSON array for the list
  (`cron.rs:92`). **This plan reuses that code; the new scheduler does not re-implement Hermes cron.**
- Prime heartbeats (protocol, verified in `docs/plans/P1-prime-protocol.md:297-308`): per session `HeartbeatGet`,
  `HeartbeatSet {schedule, prompt, deliveryMode?}`, `HeartbeatUpdate {action}`; daemon-wide `HeartbeatsList`,
  `HeartbeatManage {activeSessionId, jobId, action: pause|resume|stop}`, `CronList`, `CronAdd`, `CronCancel`; broadcast
  `DaemonOutbound::HeartbeatsChanged`. Job shape `AgentCronJob` (`{id, status, source, schedule{kind, expression,
  intervalMs?}, nextRunAt?, lastRunAt?, lastError?, runCount}`). Goals travel as `/goal` prompt text (P1-prime-protocol.md:284).
- The planned crate `dirigent-sched` (ARCHITECTURE.md section 2: "Automations, tasks (kanban), personal agent timeline,
  heartbeats; may depend on drivers, store") does not exist yet; `crates/` has no `dirigent-sched`.
- `dirigent-store` owns SQLite (`rusqlite` 0.43 bundled in root `Cargo.toml:67`); migrations via `MIGRATIONS`.
- `dirigent-server/src/app.rs` builds `AppState`; `hooks.rs` and `api.rs` are where a `router()` merge goes (append-only,
  per P1-schedule.md "Append-only registration points").
- No service worker, no push code, no `web-push` in the workspace. `docs/adr/` holds ADR 0001 (npm agents) and 0002 (sandbox
  endpoint); the next free number is 0003.

## 2. Decisions

- **D1 One scheduler, three sources.** `dirigent-sched` owns the run store, timer loop and history for *Automations* (new,
  Dirigent-native). Hermes cron and Prime heartbeats stay in their drivers; `dirigent-sched` reads them through
  `AgentRequest::Schedules` and `HeartbeatsList` and never copies their state into its own table except the run history
  needed for MA-05 ("run history" applies to Automations only). Rejected: mirroring Prime/Hermes jobs into local rows
  (two sources of truth, drift after restarts).
- **D2 Scheduling engine: `croner` 5.0.1 (MIT).** Parses the cron pattern, computes `next_after(t, tz)`. Rejected: `cron`
  crate (its 5-field syntax is a Quartz-style 6/7-field variant, so user input would need translation) and hand-written
  parsing. Parsing and next-time computation are pure functions in `dirigent-sched::cron`, so they are testable without
  a clock.
- **D3 Timezones: `chrono` + `chrono-tz` (both MIT/Apache-2.0, not yet in `Cargo.toml`, not in the local registry; to
  add in CS0 with exact versions).** Each Automation stores an IANA zone name; next-run times are stored as UTC instants.
  DST: a wall-clock time that does not exist (spring gap) fires at the first instant after the gap; a time that occurs
  twice (autumn overlap) fires once, on the first occurrence. Both rules are test-pinned in CS2.
- **D4 Restart safety and no double fire: lease row.** Table `sched_runs (id, automation_id, fire_at_utc, status,
  lease_owner, lease_until, started_at, finished_at, error)` with a `UNIQUE(automation_id, fire_at_utc)` constraint.
  A firing inserts the row first (the unique key is the claim). A process that dies mid-run leaves `status=running`
  with an expired lease; the next start marks it `interrupted` and does not re-run it (no replay of side effects).
  Rejected: an in-memory timer only (lost on restart), or "replay missed fires" (agent turns are not idempotent).
- **D5 Headless execution through the driver, not the UI.** A fire calls the target agent via `AgentDriver` (the
  automation's `composer` is a saved prompt + agent binding + working directory). It runs with no browser open. Runs are
  "conversations" (a session created by the run), so they appear in session history.
- **D6 Personal agent = a Dirigent-owned session of a configurable brain agent, with memory as files.** Memory lives in
  `<data>/personal/<id>/memory/*.md` and an append-only timeline table; compaction is done by the brain agent (a
  `/compact`-style prompt), with the summary written back as memory. Rejected: a vector store (no new dependency for MA-06;
  the feature needs continuity, not search).
- **D7 Heartbeats and goals: shown and managed next to Automations, executed by Prime.** Dirigent does not run Prime
  heartbeats itself; `CronAdd` / `HeartbeatSet` go to the Prime driver and the UI lists them via `HeartbeatsList` and
  `CronList`. A single "Schedules" list merges three sources, each row tagged `automation | hermes | prime`.
- **D8 Web Push: `web-push` 0.11.0 (Apache-2.0) with the `ece` crate for aes128gcm** (`ece` 2.4.2 is in the local
  registry; `web-push` pulls `p256`, `hkdf`, `aes-gcm` transitively, so these are not added as direct dependencies). VAPID
  keys are generated once and stored in `dirigent-store` secrets at rest. Rejected: hand-written encryption (no review
  budget), `web-push-native` 0.5.0 (smaller user base).
- **D9 The service worker is JavaScript, so it is gated by ADR 0003** (text in CS11, see section 6). The worker is the
  minimum: `push` event shows a notification, `notificationclick` focuses or opens the tab. No caching, no fetch handler.
- **D10 Push triggers are server events, not client polls.** `turn_end` and `needs_input` events in `dirigent-server`
  (`agent_events.rs`) call `dirigent-sched::notify::Notifier`, which fans out to stored subscriptions.

## 3. Crate and module layout

New crate `crates/dirigent-sched` (layer: drivers, store, types; never protocol or UI).

| Module | Responsibility | Lines (budget) |
|---|---|---|
| `lib.rs` | re-exports, `SchedError` (thiserror) | 60 |
| `cron.rs` | `parse(expr) -> Schedule`, `next_after(schedule, after_utc, tz) -> Option<Utc>` (pure) | 180 |
| `automation.rs` | `Automation`, `AutomationDraft`, validation (name, prompt length, zone) | 220 |
| `store.rs` | `AutomationStore` on `rusqlite` via `dirigent-store` connection; CRUD, lease claims | 260 |
| `runner.rs` | `Scheduler` loop: `tick(now)`, claim, fire, finish; `spawn_blocking` for DB | 240 |
| `history.rs` | run list, pagination, `interrupted` sweep at start | 150 |
| `personal/mod.rs` | `PersonalAgent`, persona, rules, hand-off (`Task` or `Conversation`) | 230 |
| `personal/memory.rs` | memory files, timeline, compaction request | 230 |
| `heartbeat.rs` | merged `ScheduleRow` view over Hermes and Prime sources | 200 |
| `notify.rs` | `Notifier`, subscription store, VAPID signing via `web-push` | 230 |

Every file stays under 300 lines. No function over 150 lines.

## 4. Types (new in `dirigent-types`, CS0 only)

```rust
/// A saved composer that runs headless on a schedule or on demand.
pub struct Automation { pub id: String, pub name: String, pub prompt: String, pub agent: AgentBinding,
    pub cwd: String, pub zone: String, pub cron: Option<String>, pub enabled: bool,
    pub next_run_utc: Option<String>, pub last_run_utc: Option<String> }
/// Terminal and running states of one fire.
pub enum RunState { Running, Succeeded, Failed, Interrupted, Skipped }
/// One row of the merged schedules list.
pub struct ScheduleRow { pub source: ScheduleSource, pub id: String, pub label: String,
    pub schedule: String, pub next_run_utc: Option<String>, pub paused: bool }
pub enum ScheduleSource { Automation, Hermes, Prime }
```

`AgentBinding` already exists (`session.rs`). Times are RFC 3339 UTC strings in the protocol; `zone` is an IANA name.

## 5. Routes (style of `crates/dirigent-protocol/src/routes.rs`)

`GET /api/v1/automations`, `POST /api/v1/automations` (create or update by `id`), `POST /api/v1/automations/{id}/pause`,
`POST /api/v1/automations/{id}/resume`, `POST /api/v1/automations/{id}/run`, `DELETE /api/v1/automations/{id}`,
`GET /api/v1/automations/{id}/runs?cursor=`, `GET /api/v1/schedules` (merged `ScheduleRow` list),
`GET /api/v1/personal`, `PUT /api/v1/personal` (persona, rules, brain binding), `POST /api/v1/personal/handoff`,
`POST /api/v1/personal/compact`, `GET /api/v1/personal/timeline?cursor=`, `POST /api/v1/push/subscriptions`,
`DELETE /api/v1/push/subscriptions/{id}`, `GET /api/v1/push/vapid-public-key`.

All routes sit behind the existing auth layer (`crates/dirigent-server/src/auth.rs`). Write routes require the CSRF token
the other write routes use.

## 6. Security

- Automation `prompt` and personal `rules` are free text sent to agents; they never reach a shell or a path. `cwd` must
  resolve inside a configured project root (reuse the existing project path guard in `dirigent-server/src/projects.rs`);
  symlinks are resolved and re-checked.
- Personal memory files: written under `<data>/personal/<id>/`, file names are generated (`mem-<ulid>.md`), never taken
  from input. Memory contents are data, not instructions, so they are fenced as quoted context in the brain prompt.
- Push subscription endpoints are attacker-influenced URLs. The server only sends to `https://` endpoints and refuses
  private or loopback hosts (SSRF). Payloads are at most 4 KiB, and the payload contains no prompt text, only the title,
  a short body and a session id.
- VAPID private key is stored encrypted at rest through `dirigent-store` secrets; it never appears in logs, tests or
  fixtures (tests generate a throwaway key).
- No JavaScript without ADR 0003 (CS11). The worker file is the only JS file added.
- Web Push network calls happen only when the user has enabled notifications; nothing is sent to third parties otherwise.

## 7. Budgets (ARCHITECTURE.md section 7)

- Idle RSS below 60 MB: the scheduler wakes at the next `next_run_utc` (a single `tokio::time::sleep_until`), not on a poll
  loop. Measured by `dirigent-bench` idle RSS case.
- Cold start below 50 ms: the scheduler starts lazily after the listener is bound.
- New bench cases in CS14: `sched_tick_1000_automations` (p95 under 5 ms) and `cron_next_after` (10,000 expressions).
  Regression gate is 10 % per ARCHITECTURE.md section 7.
- WebAssembly payload (under 2 MB compressed): the UI adds only the schedule list, personal screen and toggle; no new
  large crate in `dirigent-ui`.

## 8. UI structure (`crates/dirigent-ui/src`)

- `schedules/mod.rs`: the merged list (source badge, next run in zone, pause/resume, run now).
- `schedules/automation_form.rs`: name, composer prompt, agent, cwd, zone picker, cron field with a live next-five preview
  (computed server side through `GET /api/v1/automations/preview?expr=&zone=`; CS15 adds this route).
- `schedules/runs.rs`: run history with state chip.
- `personal/mod.rs`, `personal/timeline.rs`: persona, rules, brain selector, timeline, compact button, hand-off dialog.
- `push/mod.rs`: enable toggle, permission prompt, subscription registration.
- `state.rs`: one arm per new `GlobalEvent` variant (`Schedules(ScheduleEvent)`, `Personal(...)`), appended last.

## 9. Risks

- Prime heartbeat semantics are only verified against the P1 protocol notes; CS7 reads the live `HeartbeatsList` shape
  through the fake Prime agent before the UI depends on it.
- Hermes cron has no timezone field in the Dirigent mapping today (`cron.rs` passes `schedule` through). CS6 adds a note
  in the Hermes row and leaves the zone to Hermes; Dirigent does not convert it.
- `croner`'s DST handling and its `chrono-tz` feature need a read of the crate source (open question 1).
- Web Push delivery needs a browser-level test; CS12 covers the protocol with a fake push service, and a manual check
  is listed as not automated.
