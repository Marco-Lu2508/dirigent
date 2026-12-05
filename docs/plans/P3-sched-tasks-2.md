# P3 scheduling tasks, part 2: heartbeat read path, heartbeat commands, personal store (CS7-CS9)

Design: [P3-sched.md](P3-sched.md) (D1-D10, layout section 3, routes section 5, security section 6).
Part 1: [P3-sched-tasks-1.md](P3-sched-tasks-1.md) (CS0-CS6). Part 3: [P3-sched-tasks-3.md](P3-sched-tasks-3.md) (CS10-CS12). Parts 4-5: [P3-sched-tasks-4.md](P3-sched-tasks-4.md) (CS13-CS14), [P3-sched-tasks-5.md](P3-sched-tasks-5.md) (CS15-CS16, wave and ownership tables). Rules for every task are the same as in part 1.

Additional rules for part 2:

- Prime is reached only through `AgentDriver` (`crates/dirigent-drivers/src/prime/admin.rs`, `AgentRequest::Schedules`
  and the heartbeat commands). No task links `pa-*` crates or the `dirigent-prime` wire types from `dirigent-sched`.
- The personal agent and push never call a model in tests; the brain is `dirigent-fake-agent` or `dirigent-fake-prime`.
- Web Push tests never open a network socket: the push client is behind a trait (`PushSender`) with a recording fake.

## Wave table (part 2)

| Wave | Tasks | Model | Size | Owns (exclusive) |
|---|---|---|---|---|
| 5 | CS7 (Prime and Hermes read path), CS9 (personal store and memory files) | Haiku, Sonnet | M, M | `heartbeat.rs`; `personal/mod.rs`, `personal/memory.rs` |
| 6 | CS8 (heartbeat and goal commands) | Haiku | M | `heartbeat/` (moved from CS7's file) |

CS8 needs CS7's read code, so it is in wave 6, not 5. Waves 6-9 for the rest of the plan: see tasks-5 (ownership table).

## CS7 Prime and Hermes read path into the merged list (Haiku; M; wave 5; needs: CS6)

Creates: `crates/dirigent-sched/tests/read_path.rs`, `crates/dirigent-sched/tests/fixtures/prime_heartbeats.json` (hand-written, shape of
`HeartbeatsList` from `docs/plans/P1-prime-protocol.md` section "Heartbeats"), `crates/dirigent-sched/src/heartbeat.rs` (reads only).
Modifies: `crates/dirigent-sched/src/lib.rs` (one `pub mod heartbeat` line if CS6 did not add it).
Files of `dirigent-drivers` are not modified here; the call uses the existing `AgentRequest::Schedules` path.

Behaviour: `pub async fn read_sources(driver: &dyn AgentDriver, agent: &AgentRef) -> SourceRead` calls `AgentRequest::Schedules`
only when `AgentCapabilities.heartbeats` is true. Each returned `ScheduledJob` becomes a `ScheduleRow` tagged `hermes` or `prime`
by the driver's `agent_kind`. Errors per source are recorded in `SourceRead.errors` (`Vec<SourceError { source, message }>`) and do not
fail the whole list: a Prime daemon that is down shows the Automations and Hermes rows plus an error entry. Hermes timezone:
`ScheduleRow.zone` is `None` for Hermes and Prime (Dirigent does not convert; see risk R1).
Before the UI depends on the shape, the test reads the Prime fixture through `dirigent-fake-prime` (scenario file
`crates/dirigent-fake-prime/scenarios/heartbeats.json`, created here).

Acceptance tests:

1. Setup: fake Prime with two heartbeats (one active, one paused) and fake Hermes with one cron job. Action: `read_sources`.
   Expectation: `SourceRead.rows` has three rows, tags `prime, prime, hermes`, paused row has `status = Paused`.
2. Setup: capability `heartbeats = false` on a Hermes-only agent. Action: `read_sources`. Expectation: no call to the driver
   (fake records zero `Schedules` requests); rows are empty; no error.
3. Setup: fake Prime returns a protocol error. Action: `read_sources`. Expectation: `errors` has one `prime` entry with the
   message; Hermes rows are still present.
4. Setup: fixture JSON with an unknown extra field and a `nextRunAt` that is `null`. Action: parse. Expectation: no panic,
   `next_run_utc = None`, row sorted last by CS6 merge.
5. `[M]` map `prime` rows to the `hermes` tag: test 1 fails.

Done when: tests 1-5 pass; clippy clean for `dirigent-sched`; `cargo test -p dirigent-fake-prime` passes.

## CS8 Heartbeat and goal commands through the Prime driver (Haiku; M; wave 6; needs: CS7)

Creates: `crates/dirigent-sched/src/heartbeat/commands.rs` (module `heartbeat` becomes a directory: `heartbeat/mod.rs` holds
the CS7 read code and `pub mod commands;`), `crates/dirigent-sched/tests/heartbeat_commands.rs`.
Modifies: `crates/dirigent-sched/src/heartbeat.rs` moves to `heartbeat/mod.rs` (git mv in the same commit).
Modifies: none in `dirigent-drivers`. Verified in `crates/dirigent-drivers/src/prime/admin.rs`: `HeartbeatCommand` (in
`crates/dirigent-types/src/extras.rs:170`) has `Set`, `Pause`, `Resume`, `Clear`, `Get`, mapped by `heartbeat_command`
(`admin.rs:233`) to `HeartbeatSet`, `HeartbeatUpdate` (`pause`/`resume`/`clear`), `HeartbeatGet`. Stop is not a
`HeartbeatCommand`: it goes through `AgentRequest::ScheduleAction { action: Stop }` to `Command::HeartbeatManage`
(`admin.rs:134-148`). If any of these is missing at build time, the task stops and reports (risk R2).

Behaviour:
- `pub async fn set(driver, agent, session: Option<SessionId>, draft: HeartbeatDraft) -> Result<ScheduledJob, SchedError>`
  with `HeartbeatDraft { schedule: String, prompt: String, delivery: ScheduleDelivery }`. `prompt` max 8,000 characters, `schedule`
  must parse as a cron expression through CS1 (`cron::parse`), otherwise `SchedError::InvalidSchedule`.
- `pub async fn pause | resume | stop(driver, agent, session, job_id)` map to `ScheduleAction::Pause | Resume | Stop` through
  `AgentRequest::ScheduleAction`.
- Goals: `pub fn goal_prompt(action: GoalAction) -> String` returns the `/goal` slash text
  (`status`, `clear`, `stop`, `pause`, `resume`, or `[--budget N] <objective>`; budget 1-10,000,000; objective max 2,000 chars).
  The text is sent as a prompt through `AgentRequest` in the session; the function is pure and tested without a driver.
- Deliveries other than `steer` and `follow_up` are rejected.

Acceptance tests:

1. Setup: fake Prime, session `s1`. Action: `set` with `schedule "*/15 * * * *"`, `prompt "check the build"`, `delivery steer`.
   Expectation: fake records `HeartbeatSet` with those three fields; returned job has an id.
2. Setup: same. Action: `set` with `schedule "every day"`. Expectation: `InvalidSchedule`, no driver call recorded.
3. Setup: prompt of 8,001 characters. Expectation: validation error, no driver call.
4. `goal_prompt(Objective { text: "ship P3", budget: Some(5000) })` equals `/goal --budget 5000 ship P3`; a 2,001-character objective is rejected.
5. Setup: job `j1` paused by `pause`, then `resume`. Expectation: fake records `HeartbeatUpdate` with `pause` then `resume`.
6. `[M]` send `delivery` value `"steer"` as `"follow_up"` in `set`: test 1 fails.

Done when: tests 1-6 pass; `cargo test -p dirigent-sched -p dirigent-fake-prime`; clippy clean.

## CS9 Personal agent store and memory files (Sonnet; M; wave 5; needs: CS3, CS4)

Creates: `crates/dirigent-sched/src/personal/mod.rs` (types and store facade, under 230 lines),
`crates/dirigent-sched/src/personal/memory.rs` (file store and timeline, under 230 lines),
`crates/dirigent-sched/tests/personal_store.rs`, `crates/dirigent-store/migrations/0NNN_personal.sql` (`NNN` is the next free
number at merge time; the builder reads `crates/dirigent-store/src/migrations.rs` and does not guess).
Modifies: `crates/dirigent-sched/src/lib.rs` (one `pub mod personal` line).

Schema (table `personal_timeline`): `id TEXT PRIMARY KEY, agent_id TEXT NOT NULL, seq INTEGER NOT NULL, kind TEXT NOT NULL,
body TEXT NOT NULL, created_at INTEGER NOT NULL, UNIQUE(agent_id, seq)`. Table `personal_agents`: `id, name, persona TEXT,
rules TEXT, brain_agent TEXT NOT NULL, brain_profile TEXT, created_at, updated_at`. `kind` in `message | hand_off | summary | memory`.

Behaviour:
- `PersonalAgent { id, name, persona (max 4,000 chars), rules (max 4,000 chars, one per line, max 50 lines), brain: BrainRef }`.
  `BrainRef { agent_id, profile: Option<String> }`; changing `brain` never changes the timeline or memory (continuity across
  brain switches, FEATURES MA-06 acceptance).
- Memory: files `<data>/personal/<agent_id>/memory/mem-<ulid>.md`, the file name is generated, never taken from input (security
  section 6). Writes are atomic (write to a temp file in the same directory, then rename). Symlinks in the memory directory are
  refused: the directory is checked with `symlink_metadata` before each write.
- `pub fn append(agent, kind, body) -> TimelineEntry` assigns `seq` as `max(seq)+1` inside one transaction.
- `pub fn memories(agent) -> Vec<MemoryFile>` reads files and returns them in `created` order; a file with invalid UTF-8 is skipped
  and counted, not fatal.

Acceptance tests:

1. Setup: new personal agent, `append` 3 messages. Expectation: `seq` 1, 2, 3; `UNIQUE` violated when a second writer inserts seq 2
   directly (test asserts the constraint error).
2. Setup: change `brain` from `agent A` to `agent B`. Expectation: timeline and memory list unchanged (same ids and count).
3. Setup: a directory `memory` that is a symlink to `/tmp`-like temp dir outside the data root. Action: write a memory.
   Expectation: `SchedError::UnsafePath`, nothing written outside the root.
4. Setup: a memory file with bytes `0xFF 0xFE` plus one valid file. Expectation: one memory returned, `skipped = 1`.
5. Setup: persona of 4,001 characters. Expectation: validation error.
6. `[M]` use the caller's `name` as the memory file name: test 3 or test 4 fails (path traversal check: name `../x` writes nowhere).

Done when: tests 1-6 pass; `cargo test -p dirigent-sched personal`; the `dirigent-store` migration test passes.
