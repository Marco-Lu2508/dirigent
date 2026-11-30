# Phase 1 parallel schedule, part 2: ordering, moved scope, models

Continues [P1-schedule.md](P1-schedule.md), which holds every task row. This part explains the order inside the
modules that several plans change, lists every place where scope moved between tasks (builders read the entry of
their task together with its plan section), and gives the reasons for the model choices.

## 1. Modules that several plans change

- **`dirigent-acp`** (CV-05, CV-11, CAT-7, CAT-8, HM-H4, and CAT-10b from ADR 0002). The crate has 1,330 lines and
  each of these tasks edits the session start in `session.rs`, the handshake in `connection.rs` or the update mapping
  in `mapping.rs`, so they run one after another, ordered by what waits on them: CAT-10b (wave 1: start over a byte
  stream; `session.rs`, `supervisor.rs`, new `transport.rs`), HM-H4 (wave 2, needs only HM-H3), CV-05 (wave 3, also
  takes the handshake part of CAT-7), then CV-11 and CAT-7 side by side (wave 4: CAT-7 adds only `probe.rs`, `auth.rs`
  and re-exports), then CAT-8 (wave 6, after CV-18 because it also edits the driver actor).
- **`dirigent-drivers`**. New modules never overlap: `sandbox/` (CAT-10, wave 1), `prime*` (PR-T6, wave 3),
  `hermes*` (HM-H5, wave 3), `hermes/admin.rs` (HM-H7, wave 4); `lib.rs` and `Cargo.toml` only get appended lines.
  The ACP driver files `acp.rs` and `acp/actor.rs` go HM-H4 (wave 2, literal fixes) → CV-18 (wave 5) → CAT-8 (wave 6).
- **`dirigent-fake-agent`**. `src/` belongs to HM-H3 until it merges, then to XP-FA, which writes the CV-03 and CAT-1
  step sets once against one scenario schema. Every later task adds its own `tests/<name>.rs`; the shared helpers
  `tests/support/acp.rs` and `tests/acp_client.rs` change once, in HM-H4. Dev-dependencies are append-only lines.
- **`dirigent-server`**. CV-07 (wave 2) is the skeleton for all five plans. It rewrites `app.rs` into per-module
  routers (marked `!`), adds the hook list in `hooks.rs`, and also makes `SessionManager::start_driver`, `driver(&id)`
  and `drivers()` `pub(crate)`, so that CV-25 (resume), PR-T7 (start-up re-attach) and XP-SV (admin routes) reach
  sessions and drivers without editing `sessions.rs`. After it every feature is one module per task. The four files
  that more than one plan edits run in this order:
  `sessions.rs` CV-07 → CV-14 → CAT-13 → CAT-15; `commands.rs` CV-07 → CV-14 → CAT-15;
  `startup.rs` CV-14 → PR-T7 → CAT-13; `agents_config.rs` HM-H5 → PR-T7 → PR-T9 → CAT-13.
  Route lines in `app.rs`, hooks, `ServerConfig` fields and CLI arguments are append-only after CV-07.
- **Session routes needed by several plans are built once.** XP-SV owns `sessions/control`, `sessions/question`,
  `sessions/subagent`, `sessions/extension`, every `admin/*` route (dispatched by `agent_id` to
  `AgentDriver::agent_request`, contract section 6) and the fan-in of each driver's `agent_events()` into
  `GlobalEvent::Agent` (subscribe before reading a snapshot; `Resync` on broadcast lag). CV-12 owns steer, CV-17
  compact, PR-T7 export and download, CAT-14 and CAT-15 the catalog routes, HI-H22 history.
- **`dirigent-store`**. CV-02 (schema 2) and CAT-20 (`secrets.rs`) in wave 1, CV-09 and CV-10 in wave 2, PR-T7
  (`recover_after_restart` that skips re-attachable agents, wave 4), CAT-13 (migration 3 and `catalog.rs`, wave 6).
- **`dirigent-ui`**. CV-08 (wave 1) owns the crate and creates the conversation slots, plus `controls.rs` and the
  `ControlsBar` slot in the composer for CAT-19. XP-UI (wave 2) is the only later task that edits the shared files
  (`app.rs`, `state.rs`, `socket.rs`, `items.rs`, `transcript.rs`, `index.html`, `mod` lines in `main.rs`). It creates
  placeholders for the catalog pages (`agents/`), history (`history/`), the Prime panels (`panels/`, `roster.rs`,
  `session_controls.rs`, `agent_note.rs`), the admin pages (`admin/`) and the question dialog (`question.rs`); routes
  `GlobalEvent::Catalog`, `Agent` and `HistoryChanged` to them; renders `AgentNote` and `Question` items; adds the nav
  entries and the roster section below the session list (not in `sidebar.rs`, which is CV-22's). The conversation UI
  tasks run beside it under their plan's frozen-file rule; the other UI tasks fill their placeholders from wave 3 on.
  UI tasks are built against the contract with native view-model tests. When a UI task merges before its server
  task, its browser smoke test moves to that plan's end-to-end task (CV-28, CAT-16, HM-H9, PR-T9).
- **`dirigent-history`**. Sources register in `sources/mod.rs` (append-only). `sources/pi_family/` is read-only for
  HI-H5 and HI-H6: per its module doc a family source reads `Session.header` and the entries and fills its own
  fields in its own module. The database sources (HI-H15 to HI-H18) put their fixture builders in
  `tests/support/<agent>_db.rs` and include them with `#[path]`, because `tests/support/mod.rs` belongs to HI-H20
  until it merges; HI-H17 and HI-H18 each write their own small protobuf encoder there (the one in
  `tests/proto_reader.rs` is private).
- **`dirigent-catalog`**. One module per task. New error enums live in the module that introduces them (`SpecError`
  in `validate.rs`, `ImportError` in `import/mod.rs`, `LoginError` in `login/mod.rs`, `InstallError` in
  `install_error.rs`, created by CAT-5 and extended by CAT-6 and CAT-11), so CAT-3's `error.rs` is never shared.
- **Root manifests.** New crates are one `members` line each (`dirigent-fake-prime` PR-T3, `dirigent-fake-llm`
  HM-H9; `dirigent-fake-hermes` comes with HM-H3). Two keys are added twice in one wave: `rustix` with the `process`
  feature (CV-07 and PR-T4, wave 2) and `dirigent-history` (HI-H22 and HI-H24, wave 3); the second merge drops its
  duplicate line.

## 2. Merges, splits and moved scope

Each entry changes the named task's spec; everything not mentioned stays as the plan says.

- **XP-FA** = CV-03 + CAT-1, one builder: both rewrite `scenario.rs`, `steps.rs` and `agent.rs`. Acceptance tests are
  the union (CV-03 tests 1 to 11, CAT-1 tests 1 to 9); CV-05, CV-11, CAT-7 and CAT-8 name XP-FA where the plans name
  CV-03 or CAT-1.
- **CV-01r** and **CAT-0g** are the open parts of CV-01 and CAT-0 (contracts part 2, section 9): `Settings::apply_patch`
  and `validate`, `Chord::parse` and `canonical`, `ShortcutSettings::validate` (CV-01 tests 5 to 7); the golden
  files of every catalog top-level type (CAT-0 test 1). CV-07 waits for CV-01r because its settings service
  calls `apply_patch`.
- **CV-05 takes the handshake part of CAT-7**, because both edit `handshake()` in `connection.rs`: advertise
  `auth.terminal = true` next to `session.compaction`, keep the announced auth methods as `AuthMethodView`s, map a
  `session/new` error -32000 to `AcpError::AuthRequired(methods)` (CAT-7 test 3 moves to CV-05's
  `acp_auth_start.rs`), add `client_fs` and `agent_cwd` through `AcpSessionConfig::new` defaults, and make the spawn
  helper in `session.rs` `pub(crate)` for the probe. CAT-7 keeps `AcpProbe` and `AcpAuth` in new files and tests 1, 2,
  4 to 9. CV-05 becomes L and Sonnet.
- **HM-H4 goes first in `dirigent-acp`** and therefore owns what CV-05 and CV-11 would otherwise add twice:
  `AcpSessionConfig::new(command, cwd)` with defaulted options (it converts every struct literal, so later fields
  need no literal edits), `agent_session_id()`, `session/load` with the replay emitted as the starting transcript, and
  `TitleChanged` from `session_info_update` (blank titles ignored; CV-05 keeps its test 3 as a regression test).
  CV-11 reuses that load path with the replay muted for resume. `env_remove_prefixes` already landed with HM-H1.
- **CAT-10 follows ADR 0002**: `bollard` behind the cargo feature `sandbox`, the manager talks to an `Engine` trait
  (production wraps `bollard`, tests use an in-memory fake), so the plan's argument goldens become goldens of the
  container create configuration; the endpoint and mount validation tests stay, and CAT-15 tests 5 to 7 run against
  the same in-memory engine instead of a fake docker CLI. **CAT-10b** (new) gives `AcpSession`
  a start over an attached `AsyncRead`/`AsyncWrite` pair with a lifecycle handle instead of a child process, because
  without a CLI the agent in the container is reached through the Engine API exec stream; CAT-15 connects the two.
- **CAT-20** (new, decision "a minimal secrets module lands in P1"): `SecretStore` in `dirigent-store` with
  `open(data_dir, env_key)`, `put`, `get`, `delete` and `names` per scope; the key comes from `DIRIGENT_SECRET_KEY`
  (base64, 32 bytes) or `<data_dir>/secrets/key`, created with mode 0600; values live in `<data_dir>/secrets/values.enc`
  under XChaCha20-Poly1305 (`chacha20poly1305`), a fresh 24-byte nonce per write, scope and name as associated data,
  written to a temp file and renamed. `Debug` redacts; no value appears in a log or an error. Tests: round trip,
  wrong key and a tampered file fail closed, the key file is 0600, the environment key wins, no value in `Debug` or
  error text. CAT-13's `SecretResolver` reads it; `DIRIGENT_SECRET_<AGENT>_<NAME>` stays as an override.
- **CAT-2** follows ADR 0001: the Hermes entry keeps only its `system` method (no community npm bridge).
- **CAT-9** tests with shell scripts only; the end-to-end run of the fake agent's `--login` is CAT-15 test 2.
- **CAT-13**: no second hub channel (catalog events are `GlobalEvent::Catalog` through CV-06's `publish_global`);
  `AppState::new(config, store, agents)` keeps its signature through a static directory adapter so tests and the bench
  keep compiling; the directory builds `PrimeDriver` and `HermesDriver` for entries with protocol `prime` or `hermes`.
- **CAT-14, CAT-15**: no WebSocket forwarding code (the global channel carries `CatalogEvent`); tests that need the
  fake-agent binary live in `crates/dirigent-fake-agent/tests/` (Cargo sets `CARGO_BIN_EXE_*` only there). CAT-15
  adds pick persistence to XP-SV's `sessions/control` instead of writing the route.
- **XP-SV** (new) replaces the route plumbing of PR-T7 and the server-side `AgentAdmin` trait of HM-H7 (contract
  section 2, "Agent-owned admin data"). Its tests use a mock driver built inside its own test files.
- **HM-H7** implements `AgentDriver::agent_request` for `HermesDriver` (profiles, skills, memory as edit and delete
  only, schedules as `ScheduledJob`, models). Its tests keep their meaning; "gateway down" is 502 `agent_unavailable`
  under the contract's error mapping, not 503.
- **HM-H5** per the decisions ("one Hermes agent in the catalog with a profile picker per session"): one driver per
  configured instance instead of `for_instance(..) -> Vec<HermesDriver>`, and `StartSession.profile` selects
  `-p <profile>`. Test 2 becomes: a `profiles = "all"` config over a temp tree yields one `hermes` driver whose
  `admin/profiles` answer lists `default` and `coder`, and a session started with `profile = "coder"` spawns
  `-p coder acp`. No driver-side queue (CV-12's server queue serves every agent). Sub-agents are subscribed where the
  gateway pushes, else polled every 2 s while the panel is visible.
- **HM-H6**: the local `state.db` reader is HI-H16 (decision). HM-H6 keeps the remote `session.list` and
  `session.transcript` mapping (`map_stored_transcript`) and the Python differential generator, and checks both its own
  mapping and HI-H16's reader against Hermes' projection (`dirigent-history` as a dev-dependency). Translated Hermes
  code gets its `THIRD_PARTY_NOTICES.md` line in the same task.
- **HM-H8b** keeps the question dialog and the flow test. Pickers are CAT-19, the context meter and compaction rows
  CV-21, the sub-agent panel PR-T8, steer and queue CV-19, "Resume" on history rows HI-H22b.
- **CV-07** also makes `start_driver`, `driver(&id)` and `drivers()` `pub(crate)` (section 1); its routes are unchanged.
- **CV-08** also creates `controls.rs` with an empty `ControlsBar` in the composer toolbar, so CAT-19 never edits
  `composer.rs`. **CV-21** shows "tokens before" on the compaction divider (PR-T8 test 6 moves there).
- **CV-09** adds the store functions `set_agent_binding` and `agent_binding`, which contract part 2 section 7 gives to
  PR-T7, and writes `profile` on insert: CV-17 (wave 3) and CV-25 need them before PR-T7 (wave 4) exists.
- **CV-14** also passes `CreateSessionRequest.profile` and `.resume` into `StartSession` and stores both (Hermes
  profiles in HM-H5, Prime adoption in PR-T7).
- **CV-17** (S becomes M): `after` folds the whole batch into the stored detail with `SessionDetail::apply` (controls,
  sub-agents, goal, autonomy, refinement and heartbeat as well as usage, commands and capabilities) and stores
  `AgentBound` through `set_agent_binding` and `set_agent_session_id`. `COMPACT_SESSION` sends
  `SessionCommand::Compact` when `capabilities.compact` is set and the slash command otherwise. New tests: a mock
  `ControlsChanged` and `AgentBound` survive a restart; a compact-capable mock receives `Compact`. PR-T7 and CAT-15
  therefore persist no session metadata themselves.
- **CV-25** resumes from the stored `AgentBinding` when there is one, else from `agent_session_id`.
- **CV-28** names every conversation task and XP-FA as needs (its scenarios come from XP-FA).
- **PR-T7** uses the contract names (contracts part 2, section 8) and keeps: start-up re-attach of bound sessions,
  `recover_after_restart(now, reattachable)`, exports (files under the data directory, single-use tokens, caps; the
  bytes come from `SessionCommand::Export`), `protocol = "prime"` agents with an owned daemon whose socket lives under
  the data directory (decision), and adoption through `CreateSessionRequest.resume` (CV-14 passes it). It drops what
  other tasks now own: steer (CV-12), compact (CV-17), `sessions/control`, `sessions/extension`, `admin/*` and the
  agent-event fan-in (XP-SV), on-demand resume (CV-25), binding and detail persistence (CV-09, CV-17), and
  `TranscriptResponse.extras` (now `detail`). Test 4 sends steer, compact, control and extension through those routes
  to the fake daemon; `Unsupported` is 422 `unsupported` and a missing login 424 `agent_auth_required`. Test 6 reads
  `admin/roster` and `GlobalEvent::Agent`.
- **PR-T6**: `Export` answers bytes (`Reply<Vec<u8>>`), so test 18 checks the bytes and PR-T7 writes the file;
  model and reasoning changes are `SetControl` on the `Model` and `Reasoning` controls; `NeedsLogin` is
  `AuthRequired { methods: [], provider }`. Tests that spawn the fake daemon's binary live in
  `crates/dirigent-fake-prime/tests/`, because Cargo sets `CARGO_BIN_EXE_*` only there; the others use the fake's
  library in-process. The same holds for PR-T4.
- **PR-T8** keeps the sub-agent tree (actions gated per capability; HM-H8b uses the same panel for Hermes), goal, the
  session's own heartbeat (`sessions/extension`), refinement, factory, roster, autonomy and export. Model and
  reasoning pickers are CAT-19, the compaction divider CV-21, the list of all scheduled jobs HM-H8a's schedules page.
- **PR-T9** adds "Prime Agent (native)" with `protocol = "prime"` to the server's built-in agents in
  `agents_config.rs` (available when `prime-agent` is on `PATH`). The catalog's `prime-agent` entry stays ACP, because
  every P1 catalog entry is ACP (catalog contract); CAT-13 keeps configured native entries in its directory.
- **HI-H20** (running) is rebased onto the integration tree before review. Its branch predates HI-H1 to HI-H9 and
  P1-C0, so today its diff deletes their sources and defines its own `TokenUsage`; it keeps them and uses
  `dirigent_types::TokenUsage` (contracts part 2, section 8).
- **HI-H22** leaves out opening a history session in Dirigent: H22 test 9 and the UI's open button are **HI-H22b**,
  after CV-25 (decision "Open in Dirigent depends on CV-25"). The section 3 approval it waits for is settled: P1-C0
  merged those names.
- **HI-H6** reads both Prime layouts, flat `sessions/<uuidv7>.jsonl` first (decision).

## 3. Models

- **Sonnet where a plan names it:** HI-H21, HI-H22, PR-T4. **Sonnet for the catalog's "watch" tasks** on protocol and
  concurrency: CAT-7, CAT-8, CAT-9, CAT-11 (single-flight jobs, locks, atomic swap), CAT-15 (four subsystems in one
  session path).
- **Sonnet for protocol or concurrency cores without a plan model:** HM-H2 (JSON-RPC over WebSocket with reconnect),
  HM-H4, CV-05 and CV-11 (the ACP core that three plans now share), HM-H5 (driver actor, warm spare), CAT-10b (ACP
  transport).
- **Opus:** PR-T6, the largest protocol and concurrency core (L); Sonnet is the fallback.
- **Haiku everywhere else**, including CAT-5 (a "watch" task on plain installer logic: review closely) and CAT-10
  (validation and a trait-faked engine). A Haiku task moves to Sonnet after two failed review rounds (ROADMAP).

## 4. Dispatch notes

- Wave 1 has 17 tasks to dispatch next to 8 running ones; with 10 to 15 builders, dispatch from the top of the table.
  The first six (CV-01r, CV-02, CV-08, CAT-2, PR-T2, PR-T3) are needed by 16 of the 21 wave 2 tasks; the other five
  wait for running work (CV-06 and HM-H2 for P0-T13, XP-FA, HM-H2 and HM-H4 for HM-H3, HI-H21 for HI-H20) and HM-H4
  also for CAT-10b.
- HM-H3 gates XP-FA, HM-H2 and HM-H4, and through them the whole ACP chain: review it first when it arrives.
  P0-T13 gates CV-06, CV-05 and HM-H2.
- Each builder gets its row (the file lists are exhaustive), its plan section and its entry in section 2 of this part.
- Merge order inside a wave is free; the reviewer resolves root `Cargo.toml` and `Cargo.lock` by the append-only rules,
  runs `just ci` after every merge, and rebases a waiting branch only when a file it touches changed.
- A task that finds it must touch a file outside its row stops and reports; the planner then either adds a
  file-order dependency or moves the edit to the owner, and re-runs `P1-schedule-check.py`.

## 5. Checking the schedule

`python3 docs/plans/P1-schedule-check.py` reads both parts and must print `OK`. It fails on an unknown dependency, a
cycle, a dependency in the same or a later wave, two tasks of one wave touching a file outside the append-only
points, and a later task touching an earlier task's file without depending on it. Run it after every change to a row.
